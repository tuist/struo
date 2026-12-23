#shellcheck shell=bash
# End-to-end specs for persisted runtime sessions.

Describe 'struo runtime'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  seed_echo_target() {
    cat > "$WORKSPACE/task.star" <<'EOF'
def _task(ctx):
    log = declare_output("stdout.log")
    run_action(argv = ["/bin/sh", "-c", "printf out"], outputs = [log], stdout = log, cacheable = False)
    return {}

task = target_kind(verbs = [verb("run", ["default"])], impl = _task)
EOF
    cat > "$WORKSPACE/struo.star" <<'EOF'
load("task.star", "task")

task(name = "Echo")
EOF
  }

  It 'starts a target session and reads persisted logs'
    seed_echo_target

    result="$(struo --format json runtime start Echo)"
    session_id="$(
      printf '%s' "$result" | python3 -c 'import json, sys; print(json.load(sys.stdin)["session_id"])'
    )"

    for _ in $(seq 1 50); do
      status_json="$(struo --format json runtime status "$session_id")"
      case "$status_json" in
        *'"status":"exited"'*|*'"status":"failed"'*) break ;;
      esac
      sleep 0.1
    done

    status_json="$(struo --format json runtime status "$session_id")"
    stdout_logs="$(struo --format json runtime logs "$session_id" --source stdout)"
    stderr_logs="$(struo --format json runtime logs "$session_id" --source stderr)"

    The variable status_json should include '"status":"exited"'
    The variable status_json should include '"exit_code":0'
    The variable stdout_logs should include '"source":"stdout"'
    The variable stdout_logs should include '"message":"out"'
    The variable stdout_logs should not include '"source":"stderr"'
    The variable stderr_logs should not include '"source":"stdout"'
  End
End
