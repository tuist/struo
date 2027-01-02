_PYTHON_TOOL = tool("python", executables = ["python3", "python"])
_PYTEST_TOOL = tool("pytest", executables = ["pytest"])

def _python_attr(ctx, name, default):
    return _configured_attr(ctx, name, default)

def _python_executable(ctx, managed = False):
    requested = ctx["attr"].get("python")
    if requested:
        resolved = _resolve_host_executable(requested)
        if not resolved:
            fail(ctx["label"]["id"] + ": Python interpreter `" + requested + "` was not found")
        return resolved

    if managed:
        return host_which_optional("python3") or host_which("python")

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

def _python_facts(python):
    probe = """import json, os, platform, sys
print(json.dumps(dict(python_version=platform.python_version().rsplit('.', 1)[0],
    python_full_version=platform.python_version(), os_name=os.name, sys_platform=sys.platform,
    platform_release=platform.release(), platform_version=platform.version(), platform_system=platform.system(),
    platform_machine=platform.machine(), platform_python_implementation=platform.python_implementation(),
    implementation_name=sys.implementation.name, implementation_version='.'.join(map(str, sys.implementation.version[:3])))))"""
    return [[key, "==", "'" + value + "'"] for key, value in json_decode(host_command([python, "-I", "-S", "-c", probe])).items()]

def _python_resolve(ctx):
    requirements = sorted(ctx["attr"].get("requirements") or [])
    project = None
    unittest = []
    requires_python = ""
    if not requirements and "pyproject.toml" in ctx["files"]:
        project = toml_decode(ctx["files"]["pyproject.toml"])
        requires_python = project.get("project", {}).get("requires-python", "")
        if type(requires_python) != "string" or _pypi_constraints(requires_python) == None:
            _pyproject_error("Expected a numeric requires-python range such as >=3.11.")
    environment = _pyproject_environment(requires_python)
    if project != None:
        test_file = None
        for path in _PYPROJECT_TEST_FILES:
            test_file = _pyproject_file(ctx, path)
            if test_file != None:
                break
        deps, unittest = _pyproject_testenv(_pyproject_file(ctx, "tox.ini") or "")
        requirements = _pyproject_requirements(project, environment, "\n".join([test_file or ""] + deps))
    roots = [_pypi_requirement(item, environment = environment) for item in requirements]
    roots = [root for root in roots if root != None]
    if project == None and not requirements:
        _diagnostic_fail("python.requirement", "requirements", "No packages declared", "Add a requirement such as pytest>=8,<9.")
    manifest = "\n".join(requirements) + "\n"
    if requires_python:
        manifest += "requires-python: " + requires_python + "\n"
    pins = struo_lock_read(ctx, "pypi") or {}
    lines = _python_pin_lines(pins)
    current = lines and pins.get("_project", {}).get("member", {}).get("sha256") == _python_lock_checksum(manifest, lines)
    request = struo_lock_request(ctx)
    if not roots and request != None:
        return _pypi_proposal(ctx["label"]["name"], {})
    if request == None:
        depth = len([part for part in ctx["label"]["package"].split("/") if part])
        paths = [struo_lock_path(ctx, "pypi") + "/" + name + ".toml" for name in sorted(pins)]
        tests = _pyproject_tests(ctx, project, roots, unittest) if project != None else []
        markers = {name: [facts.get("marker", "") for facts in versions.values()] for name, versions in pins.items() if name != "_project"}
        attrs = {"_pins": lines if current else "", "_packages": markers, "_requires_python": requires_python}
        if not roots:
            attrs["_default_build"] = False
        if tests:
            attrs["_default_test_roots"] = ["tests"]
        return {"targets": tests, "roots": [], "owner_srcs": ["../" * depth + path for path in paths], "attrs": attrs}
    if not current or request["update"]:
        imported = _pyproject_preferences(_pyproject_file(ctx, "uv.lock")) if project != None and not pins else {}
        return _pypi_start(ctx["label"]["name"], roots, manifest, pins, request, environment, imported)
    return _pypi_proposal(ctx["label"]["name"], pins)

def _python_dependencies_impl(ctx):
    empty = ctx["attr"].get("_default_build") == False
    if empty and not ctx["attr"].get("_default_test_roots"):
        return {"label_id": ctx["label"]["id"], "names": []}
    lines = ctx["attr"].get("_pins")
    if not lines and not empty:
        struo_lock_stale(ctx, "pypi", "Python requirements or package pins changed")
    python = _python_executable(ctx, managed = True)
    probe = """import platform, sys, sysconfig
print(sys.executable)
print(sys.version.split()[0], sysconfig.get_platform(), sys.implementation.cache_tag,
      sysconfig.get_config_var('SOABI'), platform.libc_ver(), platform.mac_ver()[0],
      sys.platform, platform.system(), platform.machine(), sys.implementation.version)
"""
    if "platform_release" in lines or "platform_version" in lines:
        probe += "print(platform.release(), platform.version())"
    # Resolve version-manager shims before the runner switches to a private home.
    python, _, version = host_command([python, "-I", "-S", "-c", probe]).strip().partition("\n")
    python = python.strip()
    interpreter = _pypi_version(version.split(" ")[0])
    if not interpreter or interpreter < [3, 11]:
        fail("python_dependencies requires Python 3.11 or later")
    requires_python = ctx["attr"].get("_requires_python") or ""
    if not _pypi_matches(interpreter, _pypi_constraints(requires_python)):
        _diagnostic_fail("python.version", "python", "pyproject.toml requires Python " + requires_python + ", found " + version.split(" ")[0], "Select a compatible Python interpreter on PATH.")
    if empty:
        return {"label_id": ctx["label"]["id"], "python_dependency_set": True, "python": python,
                "packages": None, "affected_inputs": [], "identity": version, "names": []}
    uv = host_which("uv")
    identity = "struo.python.v1\x00" + version + "\x00" + host_command([uv, "--version"]).strip()
    markers = ctx["attr"]["_packages"]
    inputs = [struo_lock_path(ctx, "pypi") + "/" + name + ".toml" for name in ["_project"] + sorted(markers)]
    if ctx["verb"] == "metadata":
        return {"affected_inputs": inputs, "portable_test_configuration": _portable_test_configuration(ctx, ["python", "_pins"], [identity], {})}
    path = declare_output("packages")
    requirements = declare_output("pins.txt")
    write_path(requirements, lines)
    run_action(
        display_name = "Install Python packages · " + ctx["label"]["name"],
        argv = [
            uv, "pip", "install", "--no-config", "--no-python-downloads", "--python", python,
            "--target", path, "--only-binary", ":all:", "--no-deps", "--require-hashes",
            "--link-mode", "copy", "-r", requirements,
        ],
        env = {"UV_CACHE_DIR": execution_path(".struo/uv-cache")},
        inputs = inputs + [requirements], outputs = [path], clean_paths = [path],
        toolchain_identity = identity, identifier = ctx["label"]["id"] + ":install",
    )
    facts = _python_facts(python)
    active = [name for name, terms in markers.items() if any([not term or _pypi_marker(term, None, facts) == "" for term in terms])]
    return {
        "label_id": ctx["label"]["id"], "target_kind": "python_dependencies", "python_dependency_set": True,
        "python": python, "packages": path, "affected_inputs": inputs,
        "identity": content_sha256(lines + identity), "names": active,
    }

python_dependencies = target_kind(
    docs = "Resolve PyPI packages into struo.lock/pypi with Struo and install the pinned wheels with uv for Python 3.11 or later.",
    attrs = [
        attr("requirements", "list<string>", docs = "PyPI requirements with optional extras, version ranges and environment markers. Omit to read pyproject.toml from the resolver inputs. Use disjoint markers to pin different versions of one package.", configurable = False),
        attr("resolver_inputs", "list<string>", default = "[]", docs = "Package-relative manifest inputs. Defaults to srcs. Native projects supply pyproject.toml.", configurable = False),
        attr("_requires_python", "string", docs = "Interpreter constraint from pyproject.toml.", configurable = False),
        attr("_default_build", "bool", docs = "Skip projects without dependencies in default builds.", configurable = False),
        attr("_default_test_roots", "list<string>", docs = "Test suites discovered in pyproject.toml.", configurable = False),
        attr("python", "string", docs = "Python interpreter to install and run with. Defaults to python3 or python on PATH.", configurable = False),
        attr("_pins", "string", docs = "Package pins read from struo.lock by the resolver.", configurable = False),
        attr("_packages", "map<string, list<string>>", docs = "Environment markers by package from struo.lock.", configurable = False),
    ],
    providers = ["python_dependency_set"],
    tools = [_PYTHON_TOOL, tool("uv", executables = ["uv"])],
    verbs = [verb("build", ["default"])],
    examples = [example("python-dependencies", name = "Locked Python tests", use_when = "Run pytest without installing it into the host interpreter.")],
    lock = "pypi",
    lock_name_fold = "-_.",
    resolver = _python_resolve,
    impl = _python_dependencies_impl,
)

def _python_env(ctx):
    env = {"PYTHONDONTWRITEBYTECODE": "1"}
    for name in _python_attr(ctx, "env_inherit", []):
        value = host_env(name)
        if value:
            env[name] = value
    for name, value in _python_attr(ctx, "env", {}).items():
        env[name] = value
    return env

def _python_pytest_adapter(unittest = False, private_home = False):
    return (_python_unittest_runner() if unittest else "") + '''import argparse
from bisect import bisect_left
import json
import os
import platform
import sys

def parse_args():
    parser = argparse.ArgumentParser()
    parser.add_argument("--struo-results", required=True)
    parser.add_argument("--struo-native-results", required=True)
    parser.add_argument("--struo-target", required=True)
    parser.add_argument("--struo-paths")
    parser.add_argument("--struo-source", action="append", default=[])
    parser.add_argument("--struo-test-unit", action="append", default=[])
    parser.add_argument("--struo-inventory", action="store_true")
    parser.add_argument("--struo-unittest", action="append")
    parser.add_argument("--struo-mixed", action="store_true")
    parser.add_argument("--struo-workspace", nargs=2)
    parser.add_argument("--struo-coverage-source", action="append", default=[])
    parser.add_argument("runner_args", nargs=argparse.REMAINDER)
    args = parser.parse_args()
    args.submodules = []
    if args.struo_paths:
        with open(args.struo_paths, encoding="utf-8") as file:
            paths = json.load(file)
        args.struo_source = paths["sources"]
        args.struo_coverage_source = paths["coverage"]
        args.submodules = paths.get("submodules", [])
    if args.runner_args[:1] == ["--"]:
        args.runner_args = args.runner_args[1:]
    return args


class StruoPlugin:
    def __init__(self, target, sources, selected, submodules=()):
        self.target = target
        self.submodules = submodules
        self.sources = None if sources is None else {os.path.abspath(source) for source in sources}
        self.sorted_sources = sorted(self.sources or [])
        self.selected = set(selected)
        self.items = {}
        self.inventory = []
        self.statuses = {}
        self.attempts = {}

    def pytest_sessionstart(self, session):
        if self.sources is None:
            from pathlib import Path
            paths = session.config.getini("testpaths")
            source = getattr(session.config, "args_source", None)
            if self.submodules and (not paths or getattr(source, "name", "TESTPATHS") not in ("TESTPATHS", "ARGS")):
                session.config.option.ignore = list(session.config.option.ignore or []) + self.submodules
            for arg in [*paths, *session.config.args]:
                if not Path(arg.split("::", 1)[0]).resolve().is_relative_to(Path.cwd()):
                    import pytest
                    raise pytest.UsageError("pytest collection outside staged project: " + arg)
            return
        # Configuration comes from source paths; directory traversal preserves native ignores.
        session.config.args = ["."]

    def pytest_ignore_collect(self, collection_path):
        outcome = yield
        if self.sources is None:
            return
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
        # Subtests share the parent's node id and their runtime is part of its call.
        subtest = type(report).__name__ in ("SubtestReport", "SubTestReport")
        if subtest and status != "failed":
            return
        attempt = self.attempts.setdefault(report.nodeid, {"duration_ms": 0})
        if not subtest:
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
        if status != "skipped" and "duration_ms" in recorded:
            attempt["duration_ms"] = recorded["duration_ms"]
        if status == "failed" and "failure" in recorded:
            attempt["failure"] = recorded["failure"]
        return attempt

    def normalized(self, exit_code):
        cases = []
        for nodeid in sorted(self.items):
            item = self.items[nodeid]
            status = self.statuses.get(nodeid, "skipped")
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
    original = os.getcwd()
    if args.struo_workspace:
        workspace, root = args.struo_workspace
        os.chdir(os.path.join(workspace, root))
    plugin = StruoPlugin(args.struo_target, None if args.struo_workspace else args.struo_source, selected, args.submodules)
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
    exit_code = 0
    if args.struo_unittest:
        unit_prefix = "unittest::" if args.struo_mixed else ""
        plugin.selected = {key for key in selected if key.startswith(unit_prefix)}
        if not selected or plugin.selected:
            exit_code = run_unittest(plugin, args.struo_inventory, args.struo_unittest, unit_prefix, workspace)
        plugin.selected = set(selected) - plugin.selected
    if not args.struo_unittest or (args.struo_mixed and (not selected or plugin.selected)):
        import pytest
        pytest.hookimpl(hookwrapper=True, tryfirst=True)(StruoPlugin.pytest_ignore_collect)
        collected_unittest = bool(plugin.inventory)
        pytest_code = pytest.main(runner_args if args.struo_workspace else runner_args + (sources or ["."]), plugins=[plugin])
        if not collected_unittest or selected or pytest_code != pytest.ExitCode.NO_TESTS_COLLECTED:
            exit_code = int(pytest_code) or exit_code
    if args.struo_workspace:
        os.chdir(original)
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
    if args.struo_unittest:
        native["runner"]["type"] = "pytest+unittest" if args.struo_mixed else "unittest"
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
''' + ('''    import tempfile
    with tempfile.TemporaryDirectory(dir=os.environ["HOME"]) as home:
        os.environ["HOME"] = home
        if os.name == "nt":
            os.environ["USERPROFILE"] = home
        raise SystemExit(main())
''' if private_home else '''
    raise SystemExit(main())
''')

def _python_pytest_impl(ctx):
    managed = ctx["attr"].get("packages")
    packages = None
    native = ctx["attr"].get("_pyproject")
    unittest = ctx["attr"].get("_unittest")
    mixed = ctx["attr"].get("_mixed")
    framework = "pytest+unittest" if mixed else ("unittest" if unittest else "pytest")
    root = ctx["label"].get("package") or "."
    if native:
        inputs, links = _python_project_inputs(ctx)
        sources = []
    else:
        links = {}
        sources = glob(ctx["srcs"])
        directories = {}
        for source in sources:
            parts = source.split("/")
            for depth in range(len(parts)):
                directories["/".join(parts[:depth])] = True
        config = []
        for directory in directories:
            for name in ["conftest.py", "pytest.ini", ".pytest.ini", "pytest.toml", ".pytest.toml", "pyproject.toml", "tox.ini", "setup.cfg"]:
                path = directory + "/" + name if directory else name
                if host_file_exists(workspace_root() + "/" + path):
                    config.append(path)
        inputs = _unique(sources + config + _file_globs(_python_attr(ctx, "config", [])) + _file_globs(_python_attr(ctx, "data", [])))
    project_files = inputs if native else []
    test_dir = _test_output_dir(ctx)
    env = _python_env(ctx)
    private_home = "HOME" not in env
    if private_home:
        env["HOME"] = execution_path(test_dir + "/home")
    measured = _python_attr(ctx, "coverage_per_test", False)
    if managed:
        if ctx["attr"].get("python") or measured:
            _diagnostic_fail("python.environment", "packages", "Locked packages supply their own interpreter and do not support coverage_per_test", "Set python on python_dependencies. For coverage_per_test use an installed environment instead.")
        # Metadata walks the dependency closure separately, without providers.
        runner = []
        tools = []
        if ctx["verb"] != "metadata":
            packages = ctx["deps_by_role"]["packages"][0]
            if "pytest" not in packages["names"] and (mixed or not unittest):
                _diagnostic_fail("python.pytest", "packages", "The Python dependencies do not include pytest", "Add pytest to requirements and run `struo lock`.")
            inputs = _unique(inputs + packages["affected_inputs"])
            bootstrap = test_dir + "/native.py"
            manifest = test_dir + "/project.json"
            runner = [packages["python"], "-S", bootstrap, host_which("uv") if ctx["attr"].get("_build_project") else "", manifest]
            identity = "struo.pytest.locked.v1\x00" + packages["python"] + "\x00" + packages["identity"]
    else:
        python = _python_executable(ctx)
        version = host_command([python, "--version"], merge_stderr = True).strip()
        runner = [python]
        runner_version = host_command([python, "-c", "import pytest; print(pytest.__version__)"]).strip()
        tools = [version, runner_version]
        identity = "struo.pytest.v2\x00" + python + "\x00" + version + "\x00pytest\x00" + runner_version
    results = test_dir + "/test_results.json"
    log = test_dir + "/pytest.log"
    native_results = test_dir + "/pytest-results.json"
    adapter = test_dir + "/struo_pytest_adapter.py"
    filters = (ctx.get("test") or {}).get("filters") or []
    info = {
        "schema": "struo.test_info.v1",
        "target": ctx["label"]["id"],
        "runner": {"type": framework, "display_name": framework, "metadata": {}},
        "command": {"argv": runner + [adapter], "env": env, "cwd": "."},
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
    provider["portable_test_configuration"] = _portable_test_configuration(ctx, ["python"], tools, env)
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
    write_path(adapter, _python_pytest_adapter(unittest, private_home and not managed))
    paths = test_dir + "/pytest-paths.json"
    submodules = []
    modules = root + "/.gitmodules" if root != "." else ".gitmodules"
    if modules in project_files and (mixed or not unittest):
        config = host_command(["git", "config", "--file", modules, "--no-includes", "--null", "--list"], cwd = workspace_root())
        for entry in config.split("\0"):
            key, _, path = entry.partition("\n")
            if key.startswith("submodule.") and key.endswith(".path") and path:
                submodules.append(path)
    write_path(paths, _json_encode({"sources": sources, "coverage": coverage_sources if measured else [], "submodules": submodules}))
    action_inputs = _unique(inputs + [adapter, paths] + ([packages["packages"]] if packages and packages["packages"] else []))
    if managed:
        write_path(bootstrap, _python_native_runner())
        write_path(manifest, _json_encode({"files": project_files, "links": links, "root": root if native else None, "packages": packages["packages"], "build": ctx["attr"].get("_build_project"), "private_home": private_home}))
        action_inputs.extend([bootstrap, manifest])
    runner_args = ["--"] + _python_attr(ctx, "args", [])
    argv = runner + [adapter, "--struo-paths", paths, "--struo-results", inventory if discovery or measured else results, "--struo-native-results", native_results, "--struo-target", ctx["label"]["id"]]
    for command in unittest or []:
        argv.extend(["--struo-unittest", command])
    if mixed:
        argv.append("--struo-mixed")
    if discovery or measured:
        argv.append("--struo-inventory")
    for unit in ([] if discovery or measured else filters):
        argv.extend(["--struo-test-unit", unit])
    argv.extend(runner_args)
    run_action(
        display_name = "Run Python tests · " + ctx["label"]["name"],
        presentation = _action_metadata(context = [_action_context("python.runner", framework)]),
        source_files = _action_source_files(action_inputs),
        argv = argv,
        inputs = action_inputs,
        outputs = [inventory, log] if discovery or measured else [test_dir, results, log, native_results],
        clean_paths = [test_dir + "/home"] + ([inventory, log] if discovery or measured else [results, log, native_results]),
        create_dirs = [test_dir, test_dir + "/home"],
        env = env,
        stdout = log,
        stderr = log,
        cacheable = not discovery and not measured,
        toolchain_identity = identity,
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
        attr("packages", "target", docs = "A python_dependencies target providing locked pytest and its environment instead of host packages. Incompatible with coverage_per_test.", configurable = False),
        attr("_pyproject", "bool", docs = "Suite generated from pyproject.toml with project and src imports.", configurable = False),
        attr("_build_project", "bool", docs = "Build the local project for native tests.", configurable = False),
        attr("_unittest", "list<string>", docs = "Native unittest commands from tox.ini.", configurable = False),
        attr("_mixed", "bool", docs = "Run pytest alongside native unittest commands.", configurable = False),
        attr("python", "string", docs = "Python interpreter name, absolute path, or workspace-relative path. With python_dependencies, set this on the dependency target instead.", configurable = False),
        attr("config", "list<string>", default = "[\"pyproject.toml\", \"pytest.ini\", \"conftest.py\"]", docs = "Additional configuration inputs. Pytest configuration and conftest.py along source paths are tracked automatically.", configurable = False),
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
    deps = [
        dep("deps", [], "Targets whose inputs should affect this test suite."),
        dep("packages", ["python_dependency_set"], "The Python environment used for collection and execution.", max_count = 1, attribute = True),
    ],
    providers = ["struo_test_info"],
    verbs = [verb("test", ["default", "test_results", "logs"]), verb("test-discovery", ["test_inventory"])],
    tools = [_PYTHON_TOOL, _PYTEST_TOOL],
    examples = [example("pytest-test-minimal", name = "Minimal pytest suite", use_when = "You want Python tests with exact case execution and automatic file batching.")],
    impl = _python_pytest_impl,
)
