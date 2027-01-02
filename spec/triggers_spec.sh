#shellcheck shell=bash

Describe 'activated trigger simulation'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  It 'fails the trigger list when a declared trigger is invalid'
    cat > "$WORKSPACE/struo.star" <<'EOF'
trigger(name = "pr", on = {"event": "no.such.event"}, invoke = [])
EOF
    When call struo --format json query triggers
    The status should equal 1
    The stdout should include '"diagnostics":[{'
  End

  commit_trigger_workspace() {
    git -C "$WORKSPACE" add .
    git -C "$WORKSPACE" -c user.name=Test -c user.email=test@example.invalid commit -qm "$1"
    REVISION=$(git -C "$WORKSPACE" rev-parse HEAD)
    printf '{"event":"vcs.ref_changed","ref":"refs/heads/main","revision":"%s"}\n' "$REVISION" > "$SPEC_ROOT/event.json"
  }

  declare_checks() {
    cat >> "$WORKSPACE/struo.star" <<'EOF'
load("modules/check.star", "check")

def checks():
    check(
        name = "core",
        message = select({"unexpected": "wrong", "default": "expected"}),
    )

directory("checks", checks)
EOF
  }

  create_trigger_workspace() {
    git -C "$WORKSPACE" init -q
    printf '.struo/\n' > "$WORKSPACE/.gitignore"
    mkdir -p "$WORKSPACE/modules" "$WORKSPACE/checks"
    cat > "$WORKSPACE/modules/check.star" <<'EOF'
def _impl(ctx):
    out = declare_output(ctx["verb"] + ".txt")
    write_path(out, _configured_attr(ctx, "message", "missing") + ":" + ctx["configuration"]["os"])
    return {"out": out}

check = target_kind(
    attrs = [attr("message", "string", required = True)],
    verbs = [verb("build", ["default"]), verb("test", ["default"])],
    impl = _impl,
)
EOF
    cat > "$WORKSPACE/struo.star" <<'EOF'
modules(paths = ["modules/*.star"])

trigger(
    id = "verify-main",
    on = {"event": "vcs.ref_changed", "refs": ["refs/heads/main"]},
    invoke = [{"target": "checks/core", "verb": "build", "configuration": {"os": "linux", "arch": "x86_64", "tokens": []}}, {"target": "checks/core", "verb": "test", "configuration": {"os": "linux", "arch": "x86_64", "tokens": []}}],
)
EOF
    declare_checks
    commit_trigger_workspace initial
    DEFINITION_REVISION=$REVISION
    struo --format json edit activate-triggers --revision "$DEFINITION_REVISION" >/dev/null
  }

  remove_candidate_trigger() {
    cat > "$WORKSPACE/struo.star" <<'EOF'
modules(paths = ["modules/*.star"])

workspace(configuration = {"tokens": ["unexpected"]})
EOF
    declare_checks
    commit_trigger_workspace candidate
  }

  run_and_inspect_trigger() {
    STRUO_CACHE_PROVIDER=unavailable struo --format json --memory-limit 512MiB run --trigger verify-main --event "$SPEC_ROOT/event.json" > "$SPEC_ROOT/run.json" || {
      cat "$SPEC_ROOT/run.json" >&2
      return 1
    }
    PATH=/usr/bin:/bin python3 - "$SPEC_ROOT/run.json" "$WORKSPACE" "$DEFINITION_REVISION" "$REVISION" <<'PY'
import json, pathlib, sys
run = json.load(open(sys.argv[1]))
assert run['mode'] == 'simulation' and run['status'] == 'passed', run
assert run['memory_limit'] == 512 * 1024 * 1024, run
assert run['selection']['definition_revision'] == sys.argv[3], run
assert run['selection']['observation']['revision'] == sys.argv[4], run
assert [o['result']['verb'] for o in run['outcomes']] == ['build', 'test'], run
for outcome in run['outcomes']:
    assert outcome['result']['outputs'], outcome
    for output in outcome['result']['outputs']:
        assert (pathlib.Path(sys.argv[2]) / output).read_text() == 'expected:linux', output
stored = json.load(open(pathlib.Path(sys.argv[2]) / '.struo/triggers/runs' / (run['id'] + '.json')))
assert stored == run
print('activated obligations and explicit configuration preserved')
PY
  }

  It 'runs the activated obligations after the candidate deletes its trigger without merging candidate defaults'
    create_trigger_workspace
    remove_candidate_trigger

    When call run_and_inspect_trigger
    The status should be success
    The stdout should equal 'activated obligations and explicit configuration preserved'
  End

  check_trigger_budgets() {
    python3 - <<'PY'
import json, os, pathlib, subprocess
root = pathlib.Path(os.environ['WORKSPACE'])
event_path = pathlib.Path(os.environ['SPEC_ROOT']) / 'event.json'
command = [os.environ['STRUO_BIN'], '-C', str(root)]
cli = subprocess.run(command + ['--format', 'json', '--memory-limit', '64MiB', 'run', '--trigger', 'verify-main', '--event', str(event_path)], capture_output=True, text=True, timeout=30)
assert cli.returncode == 1, (cli.stdout, cli.stderr)
record = json.loads(cli.stdout)
assert record['status'] == 'failed' and record['memory_limit'] == 64 * 1024 * 1024, record
assert record['diagnostics'][0]['code'] == 'trigger_preparation_failed', record
assert not (root / '.struo/out').exists()
request = {'jsonrpc': '2.0', 'id': 1, 'method': 'tools/call', 'params': {'name': 'struo_run_trigger', 'arguments': {'id': 'verify-main', 'event': json.loads(event_path.read_text())}}}
for budget, status in [(64, 'failed'), (512, 'passed')]:
    process = subprocess.run(command + ['--memory-limit', f'{budget}MiB', 'mcp', '--allow-run'], input=json.dumps(request) + '\n', capture_output=True, text=True, timeout=30)
    assert process.returncode == 0, process.stderr
    result = json.loads(process.stdout)['result']
    record = result['structuredContent']['result']
    assert record['status'] == status and 0 < record['memory_limit'] < budget * 1024 * 1024, record
    if status == 'failed':
        assert result['isError'] and record['diagnostics'][0]['code'] == 'trigger_preparation_failed', result
        assert not (root / '.struo/out').exists()
    else:
        assert not result.get('isError') and len(record['outcomes']) == 2, result
        for outcome in record['outcomes']:
            assert outcome['status'] == 'passed' and outcome['result']['outputs'], outcome
            for output in outcome['result']['outputs']:
                assert (root / output).read_text() == 'expected:linux', output
print('CLI and MCP enforce the configured trigger budget')
PY
  }

  It 'enforces loading budgets through CLI and MCP worker threads'
    create_trigger_workspace

    When call check_trigger_budgets
    The status should be success
    The stdout should equal 'CLI and MCP enforce the configured trigger budget'
  End

  It 'does not use a candidate narrowed ref or invocation selection'
    create_trigger_workspace
    cat > "$WORKSPACE/struo.star" <<'EOF'
modules(paths = ["modules/*.star"])

trigger(
    id = "verify-main",
    on = {"event": "vcs.ref_changed", "refs": ["refs/heads/other"]},
    invoke = [{"target": "checks/core", "verb": "build", "configuration": {"os": "linux", "arch": "x86_64", "tokens": []}}],
)
EOF
    declare_checks
    commit_trigger_workspace narrowed

    When call run_and_inspect_trigger
    The status should be success
    The stdout should equal 'activated obligations and explicit configuration preserved'
  End

  It 'rejects a dirty checkout before evaluation'
    create_trigger_workspace
    printf '\n# dirty\n' >> "$WORKSPACE/struo.star"

    When call struo --format json run --trigger verify-main --event "$SPEC_ROOT/event.json"
    The status should equal 2
    The stderr should include 'trigger_dirty_checkout'
    The stdout should be blank
    The path "$WORKSPACE/.struo/out" should not be exist
  End

  It 'rejects a different source revision before evaluation'
    create_trigger_workspace
    remove_candidate_trigger
    printf '{"event":"vcs.ref_changed","ref":"refs/heads/main","revision":"%s"}\n' "$DEFINITION_REVISION" > "$SPEC_ROOT/event.json"

    When call struo --format json run --trigger verify-main --event "$SPEC_ROOT/event.json"
    The status should equal 2
    The stderr should include 'trigger_revision_mismatch'
    The stdout should be blank
  End

  It 'fails the aggregate when a candidate removes an activated target'
    create_trigger_workspace
    sed -i.bak '/^directory("checks", checks)$/d' "$WORKSPACE/struo.star"
    rm "$WORKSPACE/struo.star.bak"
    commit_trigger_workspace removed-target

    When call struo --format json run --trigger verify-main --event "$SPEC_ROOT/event.json"
    The status should equal 1
    The stdout should include '"status":"failed"'
    The stdout should include 'no target matches'
    The path "$WORKSPACE/.struo/out" should not be exist
  End

  It 'checks every selected verb before executing an earlier valid root'
    create_trigger_workspace
    sed -i.bak 's/, verb("test", \["default"\])//' "$WORKSPACE/modules/check.star"
    rm "$WORKSPACE/modules/check.star.bak"
    commit_trigger_workspace removed-verb

    When call struo --format json run --trigger verify-main --event "$SPEC_ROOT/event.json"
    The status should equal 1
    The stdout should include '"status":"failed"'
    The stdout should include 'does not expose'
    The path "$WORKSPACE/.struo/out" should not be exist
  End

  It 'refuses a trigger that would pass without starting its loop'
    create_trigger_workspace
    cat >> "$WORKSPACE/struo.star" <<'EOF'

def release(inputs):
    fail("the loop ran")

directory("workflows", lambda: loop(name = "release", run = release))
EOF
    sed -i.bak 's/"tokens": \[\]}}\],$/"tokens": []}}, {"target": "workflows\/release", "verb": "run", "configuration": {"os": "linux", "arch": "x86_64", "tokens": []}}],/' "$WORKSPACE/struo.star"
    rm "$WORKSPACE/struo.star.bak"
    commit_trigger_workspace loop
    struo --format json edit activate-triggers --revision "$REVISION" >/dev/null

    When call struo --format json run --trigger verify-main --event "$SPEC_ROOT/event.json"
    The status should equal 1
    The stdout should include '"status":"failed"'
    The stdout should include '"code":"trigger_loop_unsupported"'
    The stdout should include 'struo run workflows/release'
    The path "$WORKSPACE/.struo/out" should not be exist
  End

  It 'keeps a failed invocation in the aggregate instead of returning green'
    create_trigger_workspace
    cat > "$WORKSPACE/modules/check.star" <<'EOF'
def _impl(ctx):
    if ctx["verb"] == "test":
        run_action(argv = [host_which("false")], outputs = [])
    else:
        out = declare_output("build.txt")
        write_path(out, "built")
    return {}

check = target_kind(
    attrs = [attr("message", "string", required = True)],
    verbs = [verb("build", ["default"]), verb("test", ["default"])],
    impl = _impl,
)
EOF
    commit_trigger_workspace failed-test

    When call struo --format json run --trigger verify-main --event "$SPEC_ROOT/event.json"
    The status should equal 1
    The stdout should include '"status":"failed"'
    The stdout should include '"status":"passed"'
    The stdout should include 'exit code 1'
  End

  create_test_gate() {
    git -C "$WORKSPACE" init -q -b main
    printf '.struo/\n' > "$WORKSPACE/.gitignore"
    cat > "$WORKSPACE/struo.star" <<'EOF'
node_test(name = "broken", entry = "broken.test.mjs")
node_test(name = "working", entry = "working.test.mjs")

def verify(inputs):
    if not test(["broken"]).ok:
        fail("tests failed")

loop(name = "gate", run = verify)
trigger(
    id = "verify-main",
    on = {"event": "vcs.ref_changed", "refs": ["refs/heads/main"]},
    invoke = [
        {"target": name, "verb": "test", "configuration": {"os": "linux", "arch": "x86_64", "tokens": []}}
        for name in ["broken", "working"]
    ],
)
EOF
    echo 'import { test } from "node:test"; test("broken", () => { throw Error("failed"); });' > "$WORKSPACE/broken.test.mjs"
    echo 'import { test } from "node:test"; test("working", () => {});' > "$WORKSPACE/working.test.mjs"
    commit_trigger_workspace test-reports
  }

  It 'fails a loop check and points to the failed test report'
    create_test_gate
    When call struo --format json run gate
    The status should equal 1
    The stdout should include '"status":"failed"'
    The stdout should include 'test_results.json'
  End

  It 'fails the trigger when a completed runner reports a failed test'
    create_test_gate
    struo --format json edit activate-triggers --revision "$REVISION" >/dev/null

    inspect_test_outcomes() {
      code=0
      struo --format json run --trigger verify-main --event "$SPEC_ROOT/event.json" > "$SPEC_ROOT/run.json" || code=$?
      jq -r '.status, (.outcomes[] | [.result.target, .status, .result.status] | join(" "))' "$SPEC_ROOT/run.json"
      jq '.outcomes[0] | .error | contains("test_results.json")' "$SPEC_ROOT/run.json"
      return "$code"
    }
    When call inspect_test_outcomes
    The status should equal 1
    The line 1 should equal 'failed'
    The line 2 should equal 'broken failed failed'
    The line 3 should equal 'working passed completed'
    The line 4 should equal 'true'
  End

  It 'never treats an unmatched event as a successful empty selection'
    create_trigger_workspace
    printf '{"event":"vcs.ref_changed","ref":"refs/heads/other","revision":"%s"}\n' "$REVISION" > "$SPEC_ROOT/event.json"

    When call struo --format json query trigger-plan verify-main --file "$SPEC_ROOT/event.json"
    The status should equal 2
    The stderr should include 'trigger_event_mismatch'
    The stdout should be blank
  End

  It 'inspects and activates trigger metadata without evaluating modules struo.star does not load'
    create_trigger_workspace
    printf 'fail("project code must not run")\n' > "$WORKSPACE/modules/unloaded.star"
    commit_trigger_workspace invalid-project-code

    When call struo --format json edit activate-triggers --revision "$REVISION"
    The status should be success
    The stdout should include '"activated":true'
    The stdout should include 'verify-main'
  End

  It 'activates the triggers a committed struo.star loads'
    git -C "$WORKSPACE" init -q
    printf '.struo/\n' > "$WORKSPACE/.gitignore"
    mkdir -p "$WORKSPACE/ci"
    cat > "$WORKSPACE/ci/triggers.star" <<'EOF'
def main_trigger(id):
    trigger(
        id = id,
        on = {"event": "vcs.ref_changed", "refs": ["refs/heads/main"]},
        invoke = [{"target": "checks/core", "verb": "build", "configuration": {"os": "linux", "arch": "x86_64", "tokens": []}}],
    )
EOF
    cat > "$WORKSPACE/struo.star" <<'EOF'
load("ci/triggers.star", "main_trigger")
main_trigger("committed-trigger")
EOF
    commit_trigger_workspace starlark-triggers
    sed -i 's/committed-trigger/uncommitted-trigger/' "$WORKSPACE/struo.star"

    When call struo --format json edit activate-triggers --revision "$REVISION"
    The status should be success
    The stdout should include '"activated":true'
    The stdout should include 'committed-trigger'
    The stdout should not include 'uncommitted-trigger'
  End

  It 'runs a trigger in a declared platform with typed flag values'
    git -C "$WORKSPACE" init -q
    printf '.struo/\n' > "$WORKSPACE/.gitignore"
    mkdir -p "$WORKSPACE/modules" "$WORKSPACE/checks"
    cat > "$WORKSPACE/modules/check.star" <<'EOF'
def _impl(ctx):
    out = declare_output(ctx["verb"] + ".txt")
    write_path(out, _configured_attr(ctx, "message", "missing") + ":" + ctx["configuration"]["os"])
    return {"out": out}

check = target_kind(
    attrs = [attr("message", "string", required = True)],
    verbs = [verb("build", ["default"]), verb("test", ["default"])],
    impl = _impl,
)
EOF
    cat > "$WORKSPACE/struo.star" <<'EOF'
load("modules/check.star", "check")

string_flag(name = "mode", build_setting_default = "fast", values = ["fast", "opt"])
config_setting(name = "opt_musl", match_all = ["mode=opt", "musl"])
platform(name = "linux_musl", os = "linux", arch = "x86_64", tokens = ["musl"])

trigger(
    id = "verify-main",
    on = {"event": "vcs.ref_changed", "refs": ["refs/heads/main"]},
    invoke = [
        {"target": "checks/core", "verb": "build", "configuration": {"os": "linux", "arch": "x86_64", "tokens": [], "platform": "linux_musl", "flags": {"mode": "opt"}}},
        {"target": "checks/core", "verb": "test", "configuration": {"os": "linux", "arch": "x86_64", "tokens": []}},
    ],
)
EOF
    declare_directory checks <<'EOF'
load("modules/check.star", "check")

check(name = "core", message = select({"opt_musl": "opt-musl", "mode=fast": "fast", "default": "missing"}))
EOF
    commit_trigger_workspace configured-trigger
    struo --format json edit activate-triggers --revision "$REVISION" >/dev/null
    run_configured_trigger() {
      STRUO_CACHE_PROVIDER=unavailable struo --format json run --trigger verify-main --event "$SPEC_ROOT/event.json" > "$SPEC_ROOT/run.json" || {
        cat "$SPEC_ROOT/run.json" >&2
        return 1
      }
      PATH=/usr/bin:/bin python3 - "$SPEC_ROOT/run.json" "$WORKSPACE" <<'PY'
import json, pathlib, sys
run = json.load(open(sys.argv[1]))
assert run['status'] == 'passed', run
for outcome in run['outcomes']:
    for output in outcome['result']['outputs']:
        print(outcome['result']['verb'], (pathlib.Path(sys.argv[2]) / output).read_text())
PY
    }
    When call run_configured_trigger
    The status should be success
    The stdout should include 'build opt-musl:linux'
    The stdout should include 'test fast:linux'
  End

  It 'rejects a trigger platform whose os or arch differ from the configuration'
    git -C "$WORKSPACE" init -q
    printf '.struo/\n' > "$WORKSPACE/.gitignore"
    mkdir -p "$WORKSPACE/checks"
    echo 'genrule(name = "core", outs = ["out.txt"], cmd = "echo > $@")' | declare_directory checks
    cat > "$WORKSPACE/struo.star" <<'EOF'
platform(name = "mac", os = "macos", arch = "aarch64")
trigger(
    id = "verify-main",
    on = {"event": "vcs.ref_changed", "refs": ["refs/heads/main"]},
    invoke = [{"target": "checks/core", "verb": "build", "configuration": {"os": "linux", "arch": "x86_64", "tokens": [], "platform": "mac"}}],
)
EOF
    commit_trigger_workspace mismatched-platform
    struo --format json edit activate-triggers --revision "$REVISION" >/dev/null
    When call struo --format json run --trigger verify-main --event "$SPEC_ROOT/event.json"
    The status should be failure
    The output should include 'trigger_platform_mismatch'
    The output should include 'to match platform `mac`'
  End

  It 'rejects activation by a mutable ref'
    create_trigger_workspace

    When call struo --format json edit activate-triggers --revision HEAD
    The status should equal 2
    The stderr should include 'full lowercase commit object id'
    The stdout should be blank
  End

  contend_during_discovery() {
    cat > "$SPEC_ROOT/prefix.star" <<EOF
def _resolve(ctx):
    host_command(["/bin/sh", "-c", "touch '$SPEC_ROOT/discovering'; sleep 1"], cwd = "$WORKSPACE")
    return []
EOF
    cat "$SPEC_ROOT/prefix.star" "$WORKSPACE/modules/check.star" > "$SPEC_ROOT/slow.star"
    sed 's/impl = _impl,/impl = _impl, resolver = _resolve,/' "$SPEC_ROOT/slow.star" > "$WORKSPACE/modules/check.star"
    commit_trigger_workspace slow-discovery
    struo --format json run --trigger verify-main --event "$SPEC_ROOT/event.json" > "$SPEC_ROOT/first.json" 2> "$SPEC_ROOT/first.err" &
    first_pid=$!
    for _ in $(seq 1 100); do
      [ -e "$SPEC_ROOT/discovering" ] && break
      sleep 0.05
    done
    struo --format json edit activate-triggers --revision "$DEFINITION_REVISION"
    competing_status=$?
    wait "$first_pid" || {
      cat "$SPEC_ROOT/first.json" "$SPEC_ROOT/first.err" >&2
      return 1
    }
    return "$competing_status"
  }

  It 'holds the workspace allocation before discovery so activation cannot race an active run'
    create_trigger_workspace

    When call contend_during_discovery
    The status should equal 2
    The stderr should include 'another trigger operation owns this workspace'
    The stdout should be blank
  End

  run_affected_triggers() {
    git -C "$WORKSPACE" init -q
    printf '.struo/\n' > "$WORKSPACE/.gitignore"
    mkdir -p "$WORKSPACE/modules" "$WORKSPACE/alpha" "$WORKSPACE/beta" "$WORKSPACE/gamma"
    cat > "$WORKSPACE/modules/check.star" <<'STAR'
def _impl(ctx):
    out = declare_output(ctx["verb"] + ".txt")
    write_path(out, ctx["label"]["id"])
    return {"out": out}

check = target_kind(
    attrs = [],
    verbs = [verb("build", ["default"]), verb("test", ["default"])],
    impl = _impl,
)
STAR
    cat > "$WORKSPACE/struo.star" <<'STAR'
load("modules/check.star", "check")

trigger(
    id = "verify-changes",
    on = {"event": "vcs.change_proposed", "refs": ["refs/heads/release/*"]},
    invoke = [{"affected": True, "verb": "test", "configuration": {"os": "linux", "arch": "x86_64", "tokens": ["nightly"]}}],
)
STAR
    for package in alpha beta; do
      printf 'one\n' > "$WORKSPACE/$package/data.txt"
      printf 'load("modules/check.star", "check")\ncheck(name = "%s_test", srcs = glob(["*.txt"]))\n' "$package" | declare_directory "$package"
    done
    printf 'one\n' > "$WORKSPACE/gamma/data.txt"
    printf 'load("modules/check.star", "check")\ncheck(name = "gamma_test", srcs = glob(["*.txt"]), target_compatible_with = ["nightly"])\n' | declare_directory gamma
    git -C "$WORKSPACE" add .
    git -C "$WORKSPACE" -c user.name=Test -c user.email=test@example.invalid -c commit.gpgsign=false commit -qm base
    BASE=$(git -C "$WORKSPACE" rev-parse HEAD)
    printf 'moves\n' > "$WORKSPACE/alpha/moved.txt"
    git -C "$WORKSPACE" add alpha/moved.txt
    git -C "$WORKSPACE" -c user.name=Test -c user.email=test@example.invalid -c commit.gpgsign=false commit -qm moved
    BASE=$(git -C "$WORKSPACE" rev-parse HEAD)
    printf 'two\n' > "$WORKSPACE/alpha/data.txt"
    git -C "$WORKSPACE" -c user.name=Test -c user.email=test@example.invalid -c commit.gpgsign=false commit -qam change
    REVISION=$(git -C "$WORKSPACE" rev-parse HEAD)
    struo --format json edit activate-triggers --revision "$REVISION" >/dev/null
    PATH=/usr/bin:/bin python3 - "$STRUO_BIN" "$WORKSPACE" "$BASE" "$REVISION" "$SPEC_ROOT" <<'PY'
import json, pathlib, subprocess, sys
struo, root, base, revision, scratch = sys.argv[1:]
def run(event):
    path = pathlib.Path(scratch) / 'affected-event.json'
    path.write_text(json.dumps(event))
    process = subprocess.run([struo, '-C', root, '--format', 'json', 'run', '--trigger', 'verify-changes', '--event', str(path)],
                             capture_output=True, text=True, timeout=60)
    return process.returncode, process.stdout, process.stderr
event = {'event': 'vcs.change_proposed', 'ref': 'refs/heads/release/1.2', 'revision': revision, 'base': base}
code, out, err = run(event)
record = json.loads(out)
assert code == 0 and record['status'] == 'passed', (out, err)
assert record['affected']['changed_paths'] == ['alpha/data.txt'], record['affected']
assert [o['invocation']['target'] for o in record['outcomes']] == ['alpha/alpha_test'], record['outcomes']
del event['base']
code, out, err = run(event)
record = json.loads(out)
assert code == 0 and record['affected']['mode'] == 'all_tests', (out, err)
assert sorted(o['invocation']['target'] for o in record['outcomes']) == ['alpha/alpha_test', 'beta/beta_test', 'gamma/gamma_test'], record
code, out, err = run({**event, 'ref': 'refs/heads/release/1/2'})
assert code != 0 and 'trigger_event_mismatch' in err, (out, err)
code, out, err = run({**event, 'event': 'vcs.ref_changed'})
assert code != 0 and 'trigger_event_mismatch' in err, (out, err)
git = ['git', '-C', root, '-c', 'user.name=Test', '-c', 'user.email=test@example.invalid', '-c', 'commit.gpgsign=false']
subprocess.run(git + ['mv', 'alpha/moved.txt', 'beta/moved.txt'], check=True)
subprocess.run(git + ['commit', '-qm', 'move between packages'], check=True)
moved = subprocess.run(['git', '-C', root, 'rev-parse', 'HEAD'], capture_output=True, text=True, check=True).stdout.strip()
code, out, err = run({**event, 'revision': moved, 'base': revision})
record = json.loads(out)
assert code == 0, (out, err)
assert sorted(o['invocation']['target'] for o in record['outcomes']) == ['alpha/alpha_test', 'beta/beta_test'], record
print('affected tests follow the change')
PY
  }

  It 'runs the tests a proposed change affects on a matching ref pattern'
    When call run_affected_triggers
    The status should be success
    The stdout should equal 'affected tests follow the change'
  End

  Context 'draft validation'
    Parameters
      'vcs.ref_changed' 0 '"valid": true'
      'vcs.unknown' 1 '"valid": false'
    End
    It "exits $2 when validating a trigger draft for $1"
      Data:expand
        #|{"trigger":{"id":"draft","on":{"event":"$1","refs":["refs/heads/main"]},"invoke":[{"target":"checks/core","verb":"build","configuration":{"os":"linux","arch":"x86_64","tokens":[]}}]}}
      End
      When call struo query validate-trigger
      The status should equal "$2"
      The stdout should include "$3"
    End
  End
End
