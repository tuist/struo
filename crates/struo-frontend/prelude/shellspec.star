def _shellspec_test_impl(ctx):
    attrs = ctx["attr"]
    if attrs.get("coverage_per_test"):
        return _shellspec_coverage_impl(ctx)
    shellspec = attrs.get("shellspec") or "shellspec"
    args = attrs.get("args") or []
    env = attrs.get("env") or {}
    data = attrs.get("data") or []
    labels = attrs.get("labels") or []
    timeout_ms = attrs.get("timeout_ms")
    srcs = glob(ctx["srcs"])
    inputs = []
    for src in srcs:
        inputs.append(src)
    for path in data:
        inputs.append(_package_relative(ctx, path))
    options = []
    cacheable = True
    for path in [".shellspec", ".shellspec-local"]:
        absolute = workspace_root() + "/" + path
        if host_file_exists(absolute, no_follow = True):
            if path not in inputs:
                options.append(path)
        elif host_path_exists(absolute):
            cacheable = False
    if cacheable:
        inputs.extend(options)

    test_dir = ctx["build_dir"] + "/test"
    results = test_dir + "/test_results.json"
    log = test_dir + "/shellspec.log"
    native_results = test_dir + "/native_results.txt"
    action_env = {"HOME": test_dir + "/home"}
    for key in env:
        action_env[key] = env[key]
    provider = {
        "label_id": ctx["label"]["id"],
        "target_kind": "shellspec_test",
        "affected_inputs": inputs,
        "test_info": {
            "schema": "struo.test_info.v1",
            "target": ctx["label"]["id"],
            "runner": {
                "type": "shellspec",
                "display_name": "ShellSpec",
                "metadata": {},
            },
            "command": {
                "argv": [shellspec] + args,
                "env": action_env,
                "cwd": ".",
            },
            "outputs": {
                "results": results,
                "logs": [log],
                "native_results": [native_results],
                "coverage": [],
            },
            "listing": {
                "supported": True,
                "strategy": "parse_shellspec_examples",
            },
            "filtering": {
                "case_filtering": "unsupported",
            },
            "sharding": {
                "supported": False,
            },
            "retries": {
                "supported": False,
                "default_attempts": 1,
            },
            "execution": {
                "cacheable": cacheable,
                "timeout_ms": timeout_ms,
                "run_from_workspace_root": True,
            },
            "labels": labels,
            "metadata": {},
        },
    }
    if ctx["verb"] != "test":
        return provider

    shellspec_exec = shellspec
    if "/" not in shellspec:
        shellspec_exec = host_which(shellspec)

    spec_srcs = [src for src in srcs if src.endswith("_spec.sh")]
    runner_args = [shellspec_exec] + args + spec_srcs

    script = """set -eu
mkdir -p "$HOME"
log={log}
results={results}
native_results={native_results}
: > "$native_results"
set +e
{command} > "$log" 2>&1
status=$?
set -e
cp "$log" "$native_results"
STRUO_TARGET={target} STRUO_LOG="$log" STRUO_NATIVE_RESULTS="$native_results" STRUO_STATUS="$status" {awk} {reporter} {specs} < /dev/null > "$results"
exit "$status"
""".format(
        log = _shell_quote(log),
        results = _shell_quote(results),
        native_results = _shell_quote(native_results),
        command = " ".join([_shell_quote(word) for word in runner_args]),
        specs = " ".join([_shell_quote(word) for word in spec_srcs]),
        target = _shell_quote(ctx["label"]["id"]),
        awk = _shell_quote(host_which("awk")),
        reporter = _shell_quote(_shellspec_test_results_awk()),
    )
    prepare_path(test_dir, kind = "directory", identifier = "apple_shellspec_test_dir:" + ctx["label"]["id"])
    run_action(
        display_name = "Run ShellSpec tests · " + ctx["label"]["name"],
        source_files = _action_source_files(inputs),
        argv = [host_which("sh"), "-c", script],
        inputs = inputs,
        outputs = [test_dir, results, log, native_results],
        env = action_env,
        cacheable = cacheable,
        toolchain_identity = "struo.shellspec_test.v2\x00" + shellspec,
        identifier = "shellspec_test:" + ctx["label"]["id"],
    )
    return provider

def _shellspec_test_results_awk():
    return """
function quoted(value, result, i, char) {
    result = "\\\""
    for (i = 1; i <= length(value); i++) {
        char = substr(value, i, 1)
        if (char in escaped) result = result escaped[char]
        else result = result char
    }
    return result "\\\""
}
BEGIN {
    slash = sprintf("%c", 92)
    for (i = 0; i < 32; i++) escaped[sprintf("%c", i)] = slash sprintf("u%04x", i)
    escaped[slash] = slash slash
    escaped["\\\""] = slash "\\\""
    success = ENVIRON["STRUO_STATUS"] == "0"
    status = success ? "passed" : "unknown"
    printf "{\\\"schema\\\":\\\"struo.test_results.v1\\\",\\\"target\\\":%s,\\\"runner\\\":{\\\"type\\\":\\\"shellspec\\\",\\\"metadata\\\":{}},\\\"cases\\\":[", quoted(ENVIRON["STRUO_TARGET"])
}
index($0, "It '") {
    name = substr($0, index($0, "It '") + 4)
    sub(/'.*$/, "", name)
    suite = FILENAME
    sub(/^spec\\//, "", suite)
    sub(/_spec.sh$/, "", suite)
    if (total++) printf ",\\n"
    printf "{\\\"id\\\":%s,\\\"name\\\":%s,\\\"suite\\\":%s,\\\"file\\\":%s,\\\"status\\\":%s,\\\"attempts\\\":[{\\\"status\\\":%s}],\\\"runner_metadata\\\":{}}", quoted(FILENAME ":" FNR), quoted(name), quoted(suite), quoted(FILENAME), quoted(status), quoted(status)
}
END {
    printf "],\\\"status\\\":%s,\\\"summary\\\":{\\\"total\\\":%d,\\\"passed\\\":%d,\\\"failed\\\":%d,\\\"skipped\\\":0,\\\"flaky\\\":0},\\\"artifacts\\\":{\\\"logs\\\":[%s],\\\"native_results\\\":[%s]}}\\n", quoted(success ? "passed" : "failed"), total, success ? total : 0, success ? 0 : 1, quoted(ENVIRON["STRUO_LOG"]), quoted(ENVIRON["STRUO_NATIVE_RESULTS"])
}
"""

shellspec_test = target_kind(
    docs = "Runs ShellSpec files through the generic Struo test verb and emits normalized struo.test_results.v1 results.",
    attrs = [
        attr("coverage_per_test", "bool", default = "false", docs = "Measure the complete Bash invocation as one atomic coverage unit on Linux. External child executions retain graph selection.", configurable = False),
        attr("coverage_sources", "list<string>", default = "[]", docs = "Product shell source globs to instrument, required for coverage_per_test.", configurable = False),
        attr("kcov", "string", default = "kcov", docs = "kcov executable used for opt-in Bash coverage.", configurable = False),
        attr("shellspec", "string", default = "shellspec", docs = "ShellSpec executable to invoke"),
        attr("args", "list<string>", default = "[]", docs = "Additional arguments passed to ShellSpec"),
        attr("env", "map<string,string>", default = "{}", docs = "Environment variables passed to the ShellSpec process"),
        attr("data", "list<string>", default = "[]", docs = "Additional runtime files needed by the specs, such as spec helpers"),
        attr("labels", "list<string>", default = "[]", docs = "Agent-readable labels used for filtering or policy"),
        attr("timeout_ms", "int", docs = "Optional test timeout in milliseconds"),
    ],
    deps = [
        dep("deps", ["script_action", "apple_linkable", "apple_application", "struo_test_info"], "Targets whose outputs or source changes should affect this ShellSpec test target"),
    ],
    providers = ["struo_test_info"],
    verbs = [
        verb("test", ["default", "test_results", "logs"]),
        verb("test-discovery", ["default"]),
    ],
    examples = [
        example(
            "shellspec-test-minimal",
            name = "Minimal ShellSpec test",
            use_when = "Use when modeling shell-based e2e tests that should run through Struo's generic test verb.",
        ),
    ],
    impl = _shellspec_test_impl,
)
