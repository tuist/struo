def _rust_coverage_adapter():
    return _llvm_coverage_adapter() + '''import argparse
import sys

parser = argparse.ArgumentParser()
parser.add_argument('--struo-config', required=True)
parser.add_argument('--struo-results', required=True)
parser.add_argument('--struo-native-results', required=True)
parser.add_argument('--struo-test-unit')
parser.add_argument('--struo-inventory', action='store_true')
args = parser.parse_args()
options = json.loads(pathlib.Path(args.struo_config).read_text())
output = pathlib.Path(args.struo_results)
output.parent.mkdir(parents=True, exist_ok=True)
output.unlink(missing_ok=True)
binary = str(pathlib.Path(options['binary']).resolve())
native = str(pathlib.Path(args.struo_native_results).resolve())
cwd = options.get('cwd') or '.'
if args.struo_inventory:
    for stale in output.resolve().parent.glob('discovery-*.profraw'):
        stale.unlink()
    execution = subprocess.run([binary, '--list', *options['args']], cwd=cwd, text=True, stdout=subprocess.PIPE,
        env={**os.environ, 'LLVM_PROFILE_FILE':str(output.resolve().parent / 'discovery-%p.profraw')})
    pathlib.Path(native).write_text(execution.stdout)
    if execution.returncode:
        raise SystemExit(2)
    names = [line[:-6] for line in execution.stdout.splitlines() if line.endswith(': test')]
    if len(names) != len(set(names)):
        raise SystemExit(2)
    output.write_text(json.dumps({'schema':'struo.test_inventory.v1', 'target':options['target'], 'units':[options['target'] + '::' + name for name in sorted(names)]}))
    if options.get('functions'):
        llvm_function_universe(options, sorted(str(path) for path in output.resolve().parent.glob('discovery-*.profraw')), options['functions'])
    raise SystemExit(0)
prefix = options['target'] + '::'
if not args.struo_test_unit or not args.struo_test_unit.startswith(prefix):
    raise SystemExit('coverage requires one exact current unit')
unit = args.struo_test_unit[len(prefix):]
directory = str(output.parent.resolve() / 'coverage')
shutil.rmtree(directory, ignore_errors=True)
pathlib.Path(directory).mkdir()
env = {**os.environ, 'LLVM_PROFILE_FILE': directory + '/%p.profraw'}
if options.get('hook'):
    env.update({'STRUO_PROCESS_HOOK': str(pathlib.Path(options['hook']).resolve()), 'STRUO_COVERAGE_LOADED': directory + '/loaded', 'STRUO_COVERAGE_CHILD': directory + '/children'})
else:
    env.update({'STRUO_PROCESS_TRACE': options['trace'], 'STRUO_PROCESS_TRACE_OUTPUT': directory + '/processes'})
log = str(output.parent.resolve() / 'runner.log')
execution = subprocess.run([options['reporter'], binary, str(output.resolve()), log, native, options['target'], cwd, options['report_time'], *options['args'], unit, '--exact'], env=env)
report = json.loads(output.read_text())
if [case['id'] for case in report.get('cases', [])] != [args.struo_test_unit]:
    report.pop('coverage', None)
    report['coverage_evidence'] = {'status': 'failed', 'paths': [], 'scopes': []}
else:
    report = llvm_observation(options, report, directory)
output.write_text(json.dumps(report))
raise SystemExit(execution.returncode)
'''

# Isolated coverage needs to see the processes a test starts: strace on Linux,
# the injected process hook on macOS. Other hosts have no collector, so there
# coverage_per_test is ignored and tests build and run as if it were off.
def _rust_coverage_per_test(ctx, warn = False):
    if not _rust_attr(ctx, "coverage_per_test", False):
        return False
    if host_os() in ["linux", "macos"]:
        return True
    if warn:
        analysis_warning(ctx["label"]["id"] + ": coverage_per_test is ignored on " + host_os() + ", which has no isolated coverage collector yet")
    return False

def _rust_coverage_tools(ctx, rustc, triple):
    sysroot = host_command([rustc, "--print", "sysroot"]).strip()
    tools = sysroot + "/lib/rustlib/" + triple + "/bin/"
    cov = _resolve_host_executable(_rust_attr(ctx, "llvm_cov", tools + "llvm-cov"))
    profdata = _resolve_host_executable(_rust_attr(ctx, "llvm_profdata", tools + "llvm-profdata"))
    python = _resolve_host_executable("python3")
    # Linux sees the test's processes through strace; macOS through a process
    # hook built with the host C compiler and injected into the test binary.
    trace = _resolve_host_executable("strace") if host_os() == "linux" else ""
    cc = _resolve_host_executable("cc") if host_os() == "macos" else ""
    if not cov or not profdata or not python or not (trace or cc):
        fail(ctx["label"]["id"] + ": isolated LLVM coverage requires Python 3, matching llvm-cov/llvm-profdata, and strace on Linux or a C compiler on macOS; install the compiler's llvm-tools component or set llvm_cov and llvm_profdata")
    version = host_command([cov, "--version"]).strip() + " " + host_command([rustc, "--version"]).strip()
    platform = host_command([python, "-c", "import platform;print(platform.system().lower() + '/' + platform.machine())"]).strip()
    return {"cov": cov, "profdata": profdata, "python": python, "trace": trace, "cc": cc, "version": version, "platform": platform}

def _rust_is_test_source(path):
    # Rust test code by Cargo's layout: integration tests, benchmarks and
    # examples, and unit test modules kept in `tests.rs` or a `tests/`
    # directory under `src/`.
    if not path.endswith(".rs"):
        return False
    parts = path.split("/")
    if parts[-1] == "tests.rs":
        return True
    for index, part in enumerate(parts[:-1]):
        if part in ["tests", "benches", "examples"] and (index == 0 or parts[index - 1] != "src" or part == "tests"):
            return True
    return False

def _rust_coverage_configuration(ctx, provider, rustc, triple):
    tools = _rust_coverage_tools(ctx, rustc, triple)
    thread_count = False
    for argument in _rust_attr(ctx, "args", []):
        if thread_count:
            if not argument.isdigit() or int(argument) < 1:
                fail("coverage_per_test requires a positive --test-threads value")
            thread_count = False
        elif argument == "--test-threads":
            thread_count = True
        elif argument.startswith("--test-threads="):
            value = argument[len("--test-threads="):]
            if not value.isdigit() or int(value) < 1:
                fail("coverage_per_test requires a positive --test-threads value")
        elif argument not in ["--nocapture", "--show-output", "--include-ignored", "--ignored"]:
            fail("coverage_per_test cannot safely attribute libtest argument `" + argument + "`; remove it or disable isolated coverage")
    if thread_count:
        fail("coverage_per_test requires a positive --test-threads value")
    sources = _file_globs(_rust_attr(ctx, "coverage_sources", []))
    if not sources:
        fail(ctx["label"]["id"] + ": coverage_per_test requires coverage_sources")
    inputs = _unique(_rust_source_inputs(ctx) + [_rust_crate_root(ctx, "src/lib.rs")] + _rust_runtime_data(ctx) + _rust_extra_inputs(ctx) + _rust_build_script_inputs(ctx))
    tools["test_sources"] = [path for path in inputs if path not in sources and _rust_is_test_source(path)]
    provider["affected_inputs"] = _unique((provider.get("affected_inputs") or []) + sources)
    provider["test_discovery_inputs"] = inputs
    provider["coverage_selection"] = {
        "inputs": inputs, "test_sources": tools["test_sources"], "suite_separator": "::",
        "tracked_inputs": _unique([_package_relative(ctx, path) for path in _rust_attr(ctx, "_coverage_tracked_inputs", [])]), "tool": "llvm", "tool_version": tools["version"],
        "platform": tools["platform"],
        "configuration": {"instrumentation": sources, "target": triple, "runtime": _portable_test_configuration(ctx, [], [tools["version"]], _rust_test_env(ctx, _test_output_dir(ctx)))},
    }
    return tools, sources

def _rust_coverage_actions(ctx, provider, tools, sources, binary, reporter, inputs):
    directory = _test_output_dir(ctx)
    adapter = directory + "/coverage_adapter.py"
    config = directory + "/coverage_config.json"
    inventory = directory + "/inventory.json"
    functions = directory + "/functions.json"
    hook = directory + "/process_hook.dylib" if tools["cc"] else ""
    write_path(adapter, _rust_coverage_adapter())
    write_path(config, _json_encode({"binary": binary, "reporter": reporter, "target": ctx["label"]["id"], "args": _rust_attr(ctx, "args", []), "cwd": _rust_test_cwd(ctx), "report_time": _rust_report_time(ctx), "sources": sources, "test_sources": tools["test_sources"], "functions": functions, "cov": tools["cov"], "profdata": tools["profdata"], "trace": tools["trace"], "hook": hook, "version": tools["version"]}))
    base = [tools["python"], adapter, "--struo-config", config]
    inputs = _unique(inputs + sources + [adapter, config])
    run_action(
        argv = base + ["--struo-results", inventory, "--struo-native-results", directory + "/listing.txt", "--struo-inventory"],
        inputs = inputs, outputs = [inventory, functions, directory + "/listing.txt"],
        clean_paths = [inventory, functions], create_dirs = [directory, _rust_scratch_dir(ctx) + "/test-home"],
        env = _rust_test_env(ctx, directory), cacheable = False,
        toolchain_identity = "struo.rust.coverage.discovery.v1\x00" + tools["version"], identifier = ctx["label"]["id"] + ":coverage-discovery",
    )
    if ctx["verb"] == "test-discovery":
        return
    if hook:
        hook_source = directory + "/process_hook.c"
        write_path(hook_source, _native_coverage_process_hook())
        run_action(argv = [tools["cc"], "-dynamiclib", hook_source, "-o", hook], inputs = [hook_source], outputs = [hook],
            env = _rust_process_env(), toolchain_identity = "struo.rust.coverage.hook.v1\x00" + tools["cc"], identifier = ctx["label"]["id"] + ":coverage-hook")
        inputs = inputs + [hook]
    expand_actions(
        implementation = "isolated_test_coverage_plan", inputs = [inventory, functions], outputs = [directory + "/test_results.json"],
        args = {"target": ctx["label"]["id"], "inventory": inventory, "functions": functions, "directory": directory, "argv": base, "inputs": inputs,
                "env": _rust_test_env(ctx, directory), "runner_args": [], "filters": (ctx.get("test") or {}).get("filters") or [],
                "output": directory + "/test_results.json", "success_exit_codes": [0, 1, 2, 101], "identity": "struo.rust.coverage.v1\x00" + tools["version"]},
    )
