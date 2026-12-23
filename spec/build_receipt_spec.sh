#shellcheck shell=bash

Describe 'build receipts with uninspectable host directories'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  exercise_failed_tree_fingerprint() {
    observed="$SPEC_ROOT/external"
    nested="$observed/deep"
    depth=0
    while [ "$depth" -lt 66 ]; do
      nested="$nested/d"
      depth=$((depth + 1))
    done
    mkdir -p "$nested" "$WORKSPACE/modules"
    cat > "$WORKSPACE/struo.star" <<STAR
load("modules/entries.star", "host_entries")

modules(paths = ["modules/*.star"])

host_entries(name = "entries", directory = "$observed")
STAR
    cat > "$WORKSPACE/modules/entries.star" <<'STAR'
def _entries(ctx):
    out = declare_output("entries.txt")
    write_path(out, ",".join(host_read_dir(ctx["attr"]["directory"])))
    return {"out": out}

host_entries = target_kind(
    attrs = [attr("directory", "string", required = True)],
    verbs = [verb("build", ["default"])],
    impl = _entries,
)
STAR
    for attempt in 1 2 3; do
      struo build entries --quiet >/dev/null || return
      cat "$WORKSPACE/.struo/out/entries/entries.txt"
      printf '\n'
    done
    mkdir "$observed/new"
    for attempt in 1 2; do
      struo build entries --quiet >/dev/null || return
      cat "$WORKSPACE/.struo/out/entries/entries.txt"
      printf '\n'
    done
    mkdir "$observed/last"
    struo build entries --quiet >/dev/null || return
    cat "$WORKSPACE/.struo/out/entries/entries.txt"
  }

  It 'revalidates observable entries when recursive traversal keeps failing'
    When call exercise_failed_tree_fingerprint
    The status should be success
    The output should equal 'deep
deep
deep
deep,new
deep,new
deep,last,new'
  End
End

Describe 'build receipts for recorded host answers'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  change_tracker_unavailable() {
    case "$(uname -s)" in Linux|Darwin) return 1 ;; esac
    return 0
  }

  expected_receipt_reuse() {
    case "$(uname -s)" in
      Darwin) printf 'rebuilt' ;;
      *) printf 'reused' ;;
    esac
  }

  check_receipt() {
    struo build entries --quiet > /dev/null 2> "$SPEC_ROOT/build.log" || {
      cat "$SPEC_ROOT/build.log" >&2
      return 1
    }
    if [ "$(uname -s)" = Darwin ]; then
      test ! -e "$WORKSPACE/.struo/build-receipts" || return
    fi
    if grep -q 'reused unchanged build receipt' "$SPEC_ROOT/build.log"; then
      printf '%s: reused\n' "$1"
    else
      printf '%s: rebuilt\n' "$1"
      grep -E 'build receipt|filesystem change tracker' "$SPEC_ROOT/build.log" >&2 || :
    fi
    cat "$WORKSPACE/.struo/out/entries/entries.txt"
    printf '\n'
  }

  exercise_recorded_host_answers() (
    observed="$SPEC_ROOT/external"
    mkdir -p "$observed/stable" "$WORKSPACE/modules" || return
    cat > "$WORKSPACE/struo.star" <<STAR
load("modules/entries.star", "host_entries")

modules(paths = ["modules/*.star"])

host_entries(name = "entries", directory = "$observed")
STAR
    cat > "$WORKSPACE/modules/entries.star" <<'STAR'
def _entries(ctx):
    out = declare_output("entries.txt")
    entries = ",".join(host_read_dir(ctx["attr"]["directory"]))
    probe = "found" if host_which_optional("struo-receipt-probe") else "missing"
    write_path(out, host_env("EXAMPLE_READ") + ":" + entries + ":" + probe)
    return {"out": out}

host_entries = target_kind(
    attrs = [attr("directory", "string", required = True)],
    verbs = [verb("build", ["default"])],
    impl = _entries,
)
STAR
    export STRUO_CACHE_PROVIDER=local STRUO_CHANGE_TRACKER=1
    export NO_COLOR=1 RUST_LOG=struo::commands::graph::build_receipt=debug,struo::commands::change_tracker=debug
    export EXAMPLE_READ=first EXAMPLE_UNREAD=one
    export PATH="$observed/stable:$PATH"
    struo build entries --quiet >/dev/null 2> "$SPEC_ROOT/build.log" || {
      cat "$SPEC_ROOT/build.log" >&2
      return 1
    }
    check_receipt unchanged || return
    EXAMPLE_UNREAD=two
    check_receipt 'unread variable' || return
    touch "$observed/stable/nested" || return
    check_receipt 'nested entry' || return
    EXAMPLE_READ=second
    check_receipt 'read variable' || return
    mkdir "$observed/new" || return
    check_receipt 'immediate entry' || return
    printf '#!/bin/sh\n' > "$observed/stable/struo-receipt-probe" || return
    chmod +x "$observed/stable/struo-receipt-probe" || return
    check_receipt 'executable lookup'
  )

  It 'reuses the receipt only while the answers stay unchanged'
    Skip if 'filesystem change tracker unavailable on this host' change_tracker_unavailable
    When call exercise_recorded_host_answers
    The status should be success
    The stdout should equal "unchanged: $(expected_receipt_reuse)
first:stable:missing
unread variable: $(expected_receipt_reuse)
first:stable:missing
nested entry: $(expected_receipt_reuse)
first:stable:missing
read variable: rebuilt
second:stable:missing
immediate entry: rebuilt
second:new,stable:missing
executable lookup: rebuilt
second:new,stable:found"
    if [ "$(uname -s)" != Darwin ]; then
      The stderr should include 'reason="environment"'
      The stderr should include 'reason="host path"'
    fi
  End

  exercise_non_directory_host_probes() (
    entry="$SPEC_ROOT/entry"
    mkdir -p "$WORKSPACE/modules" || return
    printf 'first' > "$entry" || return
    cat > "$WORKSPACE/struo.star" <<STAR
load("modules/entry.star", "host_entry")

modules(paths = ["modules/*.star"])

host_entry(name = "entries", entry = "$entry")
STAR
    cat > "$WORKSPACE/modules/entry.star" <<'STAR'
def _entry(ctx):
    out = declare_output("entries.txt")
    entry = ctx["attr"]["entry"]
    directory = "directory" if host_path_exists(entry + "/.") else "not a directory"
    child = "present" if host_path_exists(entry + "/child") else "missing"
    payload = host_file_read(entry) if host_file_exists(entry) else "not a file"
    write_path(out, directory + ":" + child + ":" + payload)
    return {"out": out}

host_entry = target_kind(
    attrs = [attr("entry", "string", required = True)],
    verbs = [verb("build", ["default"])],
    impl = _entry,
)
STAR
    # Let the file's metadata settle even on a whole-second filesystem.
    sleep 3
    export STRUO_CACHE_PROVIDER=local STRUO_CHANGE_TRACKER=1
    export NO_COLOR=1 RUST_LOG=struo::commands::graph::build_receipt=debug,struo::commands::change_tracker=debug
    struo build entries --quiet >/dev/null 2> "$SPEC_ROOT/build.log" || {
      cat "$SPEC_ROOT/build.log" >&2
      return 1
    }
    check_receipt 'unchanged file' || return
    printf 'second' > "$entry" || return
    check_receipt 'changed file' || return
    rm "$entry" && mkdir "$entry" && touch "$entry/child" || return
    check_receipt 'new directory'
  )

  It 'reuses absent non-directory probes without losing the file observation'
    Skip if 'filesystem change tracker unavailable on this host' change_tracker_unavailable
    When call exercise_non_directory_host_probes
    The status should be success
    The stdout should equal "unchanged file: $(expected_receipt_reuse)
not a directory:missing:first
changed file: rebuilt
not a directory:missing:second
new directory: rebuilt
directory:present:not a file"
    if [ "$(uname -s)" != Darwin ]; then
      The stderr should include 'reason="host path"'
    fi
  End

  exercise_opaque_command_path_obstruction() (
    export STRUO_CACHE_PROVIDER=local STRUO_CHANGE_TRACKER=1
    export NO_COLOR=1 RUST_LOG=struo::commands::graph::build_receipt=debug
    export PROBE_ENTRY="$SPEC_ROOT/external-entry"
    mkdir -p "$WORKSPACE/modules" || return
    cat > "$WORKSPACE/struo.star" <<'STAR'
load("modules/entries.star", "host_entries")

modules(paths = ["modules/*.star"])

host_entries(name = "entries")
STAR
    cat > "$WORKSPACE/modules/entries.star" <<'STAR'
def _entries(ctx):
    path = host_env("PROBE_ENTRY") + "/child"
    entries = host_read_dir(path)
    status = host_command([host_env("SPEC_PYTHON3"), "-c", "import errno, os, sys; exec('try: os.stat(sys.argv[1])\\nexcept OSError as e: print(errno.errorcode[e.errno])')", path]).strip()
    out = declare_output("entries.txt")
    write_path(out, status + " " + repr(entries))
    return {"out": out}

host_entries = target_kind(verbs = [verb("build", ["default"])], impl = _entries)
STAR
    struo build entries --sandbox off --quiet >/dev/null || return
    check_receipt 'unchanged' || return
    touch "$PROBE_ENTRY" || return
    check_receipt 'obstructed'
  )

  It 'invalidates opaque command receipts when an absent path becomes obstructed'
    Skip if 'filesystem change tracker unavailable on this host' change_tracker_unavailable
    When call exercise_opaque_command_path_obstruction
    The status should be success
    The stdout should equal "unchanged: $(expected_receipt_reuse)
ENOENT []
obstructed: rebuilt
ENOTDIR []"
    if [ "$(uname -s)" != Darwin ]; then
      The stderr should include 'reason="host path"'
    fi
  End

  exercise_resolver_host_answers() (
    mkdir -p "$WORKSPACE/modules" || return
    cat > "$WORKSPACE/struo.star" <<'STAR'
load("modules/entries.star", "receipt_seed")

modules(paths = ["modules/*.star"])

receipt_seed(name = "seed")
STAR
    cat > "$WORKSPACE/modules/entries.star" <<'STAR'
def _resolve(ctx):
    return {"targets": [{"name": "entries", "kind": "host_entries", "attrs": {"answer": host_env("EXAMPLE_READ")}}], "roots": []}

def _entries(ctx):
    out = declare_output("entries.txt")
    write_path(out, ctx["attr"]["answer"])
    return {"out": out}

receipt_seed = target_kind(resolver = _resolve)
host_entries = target_kind(
    attrs = [attr("answer", "string", required = True)],
    verbs = [verb("build", ["default"])],
    impl = _entries,
)
STAR
    export STRUO_CACHE_PROVIDER=local STRUO_CHANGE_TRACKER=1 STRUO_RESOLUTION_CACHE=1
    export NO_COLOR=1 RUST_LOG=struo::commands::graph=debug
    export EXAMPLE_READ=first EXAMPLE_UNREAD=one
    struo build entries --quiet >/dev/null 2> "$SPEC_ROOT/cold.log" || {
      cat "$SPEC_ROOT/cold.log" >&2
      return 1
    }
    EXAMPLE_UNREAD=two
    check_receipt 'unread after cold resolution' || return
    if [ "$(uname -s)" != Darwin ]; then
      rm -r "$WORKSPACE/.struo/build-receipts" || return
    fi
    struo build entries --quiet >/dev/null 2> "$SPEC_ROOT/warm.log" || return
    if [ "$(uname -s)" = Darwin ]; then
      test ! -e "$WORKSPACE/.struo/resolution.json" || return
    else
      grep -q 'reused the derived graph' "$SPEC_ROOT/warm.log" || {
        cat "$SPEC_ROOT/warm.log" >&2
        return 1
      }
    fi
    check_receipt 'after warm resolution' || return
    EXAMPLE_READ=second
    check_receipt 'read by resolver'
  )

  It 'retains inputs read during cold and warm graph resolution'
    Skip if 'filesystem change tracker unavailable on this host' change_tracker_unavailable
    When call exercise_resolver_host_answers
    The status should be success
    The stdout should equal "unread after cold resolution: $(expected_receipt_reuse)
first
after warm resolution: $(expected_receipt_reuse)
first
read by resolver: rebuilt
second"
    if [ "$(uname -s)" != Darwin ]; then
      The stderr should include 'reason="environment"'
    fi
  End
End
