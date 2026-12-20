_PYTHON_TOOL = tool("python", executables = ["python3", "python"])
_PYTEST_TOOL = tool("pytest", executables = ["pytest"])

def _python_attr(ctx, name, default):
    return _configured_attr(ctx, name, default)

def _python_executable(ctx):
    requested = ctx["attr"].get("python")
    if requested:
        resolved = _resolve_host_executable(requested)
        if not resolved:
            fail(ctx["label"]["id"] + ": Python interpreter `" + requested + "` was not found")
        return resolved

    for candidate in [".venv/bin/python", ".venv/Scripts/python.exe"]:
        resolved = _resolve_host_executable(candidate)
        if resolved:
            return resolved

    pytest = ""
    for candidate in [".venv/bin/pytest", ".venv/Scripts/pytest.exe", "pytest"]:
        pytest = _resolve_host_executable(candidate)
        if pytest:
            break
    if not pytest:
        fail(ctx["label"]["id"] + ": pytest was not found; install it in the workspace or make `pytest` available on PATH")

    first_line = host_file_read(pytest).split("\n")[0] if host_file_exists(pytest) and not _ends_with(pytest.lower(), ".exe") else ""
    if first_line.startswith("#!"):
        command = first_line[2:].strip().split(" ")
        if command and command[0] == "/usr/bin/env" and len(command) > 1:
            resolved = _resolve_host_executable(command[1])
        else:
            resolved = _resolve_host_executable(command[0]) if command else ""
        if resolved:
            return resolved

    runner_dir = _parent_dir(pytest)
    for candidate in [runner_dir + "/python", runner_dir + "/python.exe", "python3", "python"]:
        resolved = _resolve_host_executable(candidate)
        if resolved:
            return resolved
    fail(ctx["label"]["id"] + ": no Python interpreter capable of loading pytest was found; set the `python` attribute")

def _python_env(ctx, test_dir):
    env = {"HOME": execution_path(test_dir + "/home"), "PYTHONDONTWRITEBYTECODE": "1"}
    for name in _python_attr(ctx, "env_inherit", []):
        value = host_env(name)
        if value:
            env[name] = value
    for name, value in _python_attr(ctx, "env", {}).items():
        env[name] = value
    return env

def _python_pytest_adapter():
    return '''import argparse
from bisect import bisect_left
import json
import os
import platform
import sys

try:
    import pytest
except Exception as error:
    print("unable to import pytest: " + str(error), file=sys.stderr)
    raise SystemExit(2)


def parse_args():
    parser = argparse.ArgumentParser()
    parser.add_argument("--struo-results", required=True)
    parser.add_argument("--struo-native-results", required=True)
    parser.add_argument("--struo-target", required=True)
    parser.add_argument("--struo-paths")
    parser.add_argument("--struo-source", action="append", default=[])
    parser.add_argument("--struo-test-unit", action="append", default=[])
    parser.add_argument("--struo-inventory", action="store_true")
    parser.add_argument("--struo-coverage-source", action="append", default=[])
    parser.add_argument("runner_args", nargs=argparse.REMAINDER)
    args = parser.parse_args()
    if args.struo_paths:
        with open(args.struo_paths, encoding="utf-8") as file:
            paths = json.load(file)
        args.struo_source = paths["sources"]
        args.struo_coverage_source = paths["coverage"]
    if args.runner_args[:1] == ["--"]:
        args.runner_args = args.runner_args[1:]
    return args


class StruoPlugin:
    def __init__(self, target, sources, selected):
        self.target = target
        self.sources = {os.path.abspath(source) for source in sources}
        self.sorted_sources = sorted(self.sources)
        self.selected = set(selected)
        self.items = {}
        self.inventory = []
        self.statuses = {}
        self.attempts = {}

    def pytest_sessionstart(self, session):
        # Configuration comes from source paths; directory traversal preserves native ignores.
        session.config.args = ["."]

    @pytest.hookimpl(hookwrapper=True, tryfirst=True)
    def pytest_ignore_collect(self, collection_path):
        outcome = yield
        path = os.path.abspath(collection_path)
        if collection_path.is_dir():
            prefix = path + os.sep
            index = bisect_left(self.sorted_sources, prefix)
            if index == len(self.sorted_sources) or not self.sorted_sources[index].startswith(prefix):
                outcome.force_result(True)
        elif path not in self.sources:
            outcome.force_result(True)

    def pytest_collection_modifyitems(self, config, items):
        if not self.selected:
            return
        missing = self.selected - {item.nodeid for item in items}
        deselected = [item for item in items if item.nodeid not in self.selected]
        items[:] = [item for item in items if item.nodeid in self.selected]
        config.hook.pytest_deselected(items=deselected)
        if missing:
            import pytest
            raise pytest.UsageError("requested test units were not collected: " + ", ".join(sorted(missing)))

    def pytest_collection_finish(self, session):
        for item in session.items:
            self.inventory.append(self.target + "::" + item.nodeid)
            path = item.nodeid.split("::", 1)[0].replace(os.sep, "/")
            self.items[item.nodeid] = {
                "id": self.target + "::" + item.nodeid,
                "name": item.name,
                "suite": path,
                "file": path,
            }

    def pytest_runtest_logreport(self, report):
        if report.when not in ("setup", "call", "teardown"):
            return
        status = "passed" if report.passed else "skipped" if report.skipped else "failed"
        attempt = self.attempts.setdefault(report.nodeid, {"duration_ms": 0})
        attempt["duration_ms"] += int(round(report.duration * 1000))
        if status == "failed" and "failure" not in attempt and report.longreprtext:
            attempt["failure"] = {"message": report.longreprtext[:4000]}
        current = self.statuses.get(report.nodeid)
        if status == "failed" or current is None or (status == "skipped" and current == "passed"):
            self.statuses[report.nodeid] = status

    def attempt(self, nodeid, status):
        attempt = {"status": status}
        recorded = self.attempts.get(nodeid)
        if recorded is None:
            return attempt
        if status != "skipped":
            attempt["duration_ms"] = recorded["duration_ms"]
        if status == "failed" and "failure" in recorded:
            attempt["failure"] = recorded["failure"]
        return attempt

    def normalized(self, exit_code):
        cases = []
        for nodeid in sorted(self.items):
            item = self.items[nodeid]
            status = self.statuses.get(nodeid, "failed" if exit_code else "skipped")
            cases.append({
                **item,
                "status": status,
                "attempts": [self.attempt(nodeid, status)],
                "runner_metadata": {"nodeid": nodeid},
            })
        counts = {"passed": 0, "failed": 0, "skipped": 0}
        for case in cases:
            counts[case["status"] if case["status"] in counts else "failed"] += 1
        return {
            "schema": "struo.test_results.v1",
            "target": self.target,
            "runner": {"type": "pytest", "metadata": {}},
            "status": "passed" if exit_code == 0 else "failed",
            "summary": {
                "total": len(cases),
                "passed": counts["passed"],
                "failed": counts["failed"],
                "skipped": counts["skipped"],
                "flaky": 0,
            },
            "cases": cases,
        }


def main():
    args = parse_args()
    if args.struo_inventory:
        try:
            os.remove(args.struo_results)
        except FileNotFoundError:
            pass
        if args.struo_test_unit:
            print("fresh inventory cannot use test-unit filters", file=sys.stderr)
            return 2
    selected = []
    prefix = args.struo_target + "::"
    for unit in args.struo_test_unit:
        if not unit.startswith(prefix):
            print("test unit does not belong to target: " + unit, file=sys.stderr)
            return 2
        selected.append(unit[len(prefix):])
    plugin = StruoPlugin(args.struo_target, args.struo_source, selected)
    collector = None
    spawned = []
    if args.struo_coverage_source and not args.struo_inventory:
        import coverage
        def audit(event, arguments):
            if event in ("subprocess.Popen", "os.fork", "os.forkpty", "os.posix_spawn", "os.exec", "os.spawn", "os.system"):
                spawned.append(event)
        sys.addaudithook(audit)
        collector = coverage.Coverage(data_file=None, config_file=False, include=[os.path.abspath(path) for path in args.struo_coverage_source])
        collector.start()
    runner_args = args.runner_args + (["--collect-only"] if args.struo_inventory else [])
    sources = ["./" + path if path.startswith(("-", "@")) else path for path in args.struo_source]
    exit_code = int(pytest.main(runner_args + (sources or ["."]), plugins=[plugin]))
    if collector:
        collector.stop()
    if args.struo_inventory:
        if exit_code == 0:
            os.makedirs(os.path.dirname(args.struo_results), exist_ok=True)
            with open(args.struo_results, "w", encoding="utf-8") as file:
                json.dump({"schema": "struo.test_inventory.v1", "target": args.struo_target,
                           "units": sorted(plugin.inventory)}, file)
        return exit_code
    native = plugin.normalized(exit_code)
    native["exit_code"] = exit_code
    os.makedirs(os.path.dirname(args.struo_results), exist_ok=True)
    with open(args.struo_native_results, "w", encoding="utf-8") as file:
        json.dump(native, file, indent=2, sort_keys=True)
    normalized = dict(native)
    normalized.pop("exit_code", None)
    normalized["artifacts"] = {
        "logs": [os.path.dirname(args.struo_results) + ("/runner.log" if collector else "/pytest.log")],
        "native_results": [args.struo_native_results],
    }
    if collector:
        files = []
        complete = not spawned and len(normalized["cases"]) == 1 and exit_code == 0
        try:
            for source in sorted(set(args.struo_coverage_source)):
                absolute = os.path.realpath(source)
                relative = os.path.relpath(absolute).replace(os.sep, "/")
                if relative.startswith("../") or relative == ".." or not os.path.isfile(absolute):
                    raise ValueError("coverage source outside workspace or missing")
                _, statements, excluded, missing, _ = collector.analysis2(absolute)
                lines = sorted(set(statements) - set(excluded))
                if lines:
                    files.append({"path": relative, "line_numbers": lines,
                                  "execution_counts": [0 if line in missing else 1 for line in lines]})
        except Exception as error:
            print("incomplete coverage: " + str(error), file=sys.stderr)
            complete = False
        normalized["coverage"] = {"tool": "coverage.py", "tool_version": coverage.__version__,
                                  "platform": sys.platform + "/" + platform.machine(),
                                  "partial": not complete, "files": files}
    with open(args.struo_results, "w", encoding="utf-8") as file:
        json.dump(normalized, file, indent=2, sort_keys=True)
    return exit_code


if __name__ == "__main__":
    raise SystemExit(main())
'''

def _python_pytest_impl(ctx):
    python = _python_executable(ctx)
    sources = glob(ctx["srcs"])
    inputs = _unique(sources + _file_globs(_python_attr(ctx, "config", [])) + _file_globs(_python_attr(ctx, "data", [])))
    test_dir = _test_output_dir(ctx)
    env = _python_env(ctx, test_dir)
    measured = _python_attr(ctx, "coverage_per_test", False)
    results = test_dir + "/test_results.json"
    log = test_dir + "/pytest.log"
    native_results = test_dir + "/pytest-results.json"
    adapter = test_dir + "/struo_pytest_adapter.py"
    filters = (ctx.get("test") or {}).get("filters") or []
    info = {
        "schema": "struo.test_info.v1",
        "target": ctx["label"]["id"],
        "runner": {"type": "pytest", "display_name": "pytest", "metadata": {}},
        "command": {"argv": [python, adapter], "env": env, "cwd": "."},
        "outputs": {"results": results, "logs": [log], "native_results": [native_results], "coverage": []},
        "listing": {"supported": True, "strategy": "normalized_results"},
        "filtering": {"case_filtering": "runner_args"},
        "sharding": {"supported": True, "granularity": _python_attr(ctx, "batching", "file")},
        "retries": {"supported": False, "default_attempts": 1},
        "execution": {"cacheable": not measured, "timeout_ms": _python_attr(ctx, "timeout_ms", None), "run_from_workspace_root": True},
        "labels": _python_attr(ctx, "labels", []),
        "metadata": {},
    }
    provider = {"label_id": ctx["label"]["id"], "target_kind": "pytest_test", "affected_inputs": inputs, "test_discovery_inputs": inputs, "test_info": info}
    version = host_command([python, "--version"], merge_stderr = True).strip()
    pytest_version = host_command([python, "-c", "import pytest; print(pytest.__version__)"]).strip()
    provider["portable_test_configuration"] = _portable_test_configuration(ctx, ["python"], [version, pytest_version], env)
    coverage_sources = _file_globs(_python_attr(ctx, "coverage_sources", []))
    if measured:
        provider["affected_inputs"] = _unique(inputs + coverage_sources)
        if not coverage_sources:
            fail("coverage_per_test requires nonempty coverage_sources")
        collector_version = host_command([python, "-c", "import coverage; print(coverage.__version__)"]).strip()
        platform = host_command([python, "-c", "import sys, platform; print(sys.platform + '/' + platform.machine())"]).strip()
        provider["coverage_selection"] = {
            "inputs": inputs,
            "tool": "coverage.py",
            "tool_version": collector_version,
            "platform": platform,
            "configuration": {"instrumentation": coverage_sources, "runtime": provider["portable_test_configuration"]},
        }
    discovery = ctx["verb"] == "test-discovery"
    inventory = test_dir + "/inventory.json"
    provider["test_inventory"] = inventory
    if ctx["verb"] != "test" and not discovery:
        return provider
    write_path(adapter, _python_pytest_adapter())
    paths = test_dir + "/pytest-paths.json"
    write_path(paths, _json_encode({"sources": sources, "coverage": coverage_sources if measured else []}))
    action_inputs = _unique(inputs + [adapter, paths])
    runner_args = ["--"] + _python_attr(ctx, "args", [])
    argv = [python, adapter, "--struo-paths", paths, "--struo-results", inventory if discovery or measured else results, "--struo-native-results", native_results, "--struo-target", ctx["label"]["id"]]
    if discovery or measured:
        argv.append("--struo-inventory")
    for unit in ([] if discovery or measured else filters):
        argv.extend(["--struo-test-unit", unit])
    argv.extend(runner_args)
    run_action(
        display_name = "Run Python tests · " + ctx["label"]["name"],
        presentation = _action_metadata(context = [_action_context("python.runner", "pytest")]),
        source_files = _action_source_files(action_inputs),
        argv = argv,
        inputs = action_inputs,
        outputs = [inventory, log] if discovery or measured else [test_dir, results, log, native_results],
        clean_paths = [inventory, log] if discovery or measured else [results, log, native_results],
        create_dirs = [test_dir, test_dir + "/home"],
        env = env,
        stdout = log,
        stderr = log,
        cacheable = not discovery and not measured,
        toolchain_identity = "struo.pytest.v2\x00" + python + "\x00" + version + "\x00pytest\x00" + pytest_version,
        identifier = ctx["label"]["id"] + (":pytest-discovery" if discovery else ":pytest"),
    )
    if measured and not discovery:
        isolated_argv = [python, adapter, "--struo-paths", paths, "--struo-target", ctx["label"]["id"]]
        expand_actions(
            implementation = "isolated_test_coverage_plan",
            inputs = [inventory],
            outputs = [results],
            args = {"target": ctx["label"]["id"], "inventory": inventory, "directory": test_dir,
                    "argv": isolated_argv, "inputs": _unique(action_inputs + coverage_sources),
                    "env": env, "runner_args": runner_args,
                    "filters": filters, "output": results, "success_exit_codes": [0, 1, 2, 3, 4, 5],
                    "identity": "struo.pytest.coverage.v1\x00" + content_sha256(_json_encode(provider["coverage_selection"]))},
        )
    return provider

pytest_test = target_kind(
    docs = "Runs pytest suites through Struo with stable case discovery, exact filtering, normalized results, and file-oriented automatic batching.",
    attrs = [
        attr("python", "string", docs = "Python interpreter executable name, absolute path, or workspace-relative path. When omitted, Struo tries the workspace virtual environment before the host executable search path.", configurable = False),
        attr("config", "list<string>", default = "[\"pyproject.toml\", \"pytest.ini\", \"conftest.py\"]", docs = "Configuration and collection inputs.", configurable = False),
        attr("data", "list<string>", default = "[]", docs = "Runtime data inputs read by tests.", configurable = False),
        attr("args", "list<string>", default = "[]", docs = "Additional pytest arguments.", configurable = False),
        attr("coverage_per_test", "bool", default = "false", docs = "Measure each current test in a separate process using coverage.py for approximate coverage selection.", configurable = False),
        attr("coverage_sources", "list<string>", default = "[]", docs = "Product Python source globs instrumented by coverage.py. Paths outside this universe never authorize coverage exclusion.", configurable = False),
        attr("env", "map<string,string>", default = "{}", docs = "Environment variables for test execution.", configurable = True),
        attr("env_inherit", "list<string>", default = "[]", docs = "Host environment variables inherited by name.", configurable = False),
        attr("batching", "string", default = "\"file\"", docs = "Automatic batch granularity: `file`, `case`, or `target`.", configurable = False),
        attr("labels", "list<string>", default = "[]", docs = "Labels exposed through test discovery."),
        attr("timeout_ms", "int", docs = "Optional test timeout in milliseconds.", configurable = False),
    ],
    deps = [dep("deps", [], "Targets whose inputs should affect this test suite.")],
    providers = ["struo_test_info"],
    verbs = [verb("test", ["default", "test_results", "logs"]), verb("test-discovery", ["test_inventory"])],
    tools = [_PYTHON_TOOL, _PYTEST_TOOL],
    examples = [example("pytest-test-minimal", name = "Minimal pytest suite", use_when = "You want Python tests with exact case execution and automatic file batching.")],
    impl = _python_pytest_impl,
)
