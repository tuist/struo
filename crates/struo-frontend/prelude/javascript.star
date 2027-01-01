# `lib/node_modules` holds the package managers Node ships, such as npm.
_JAVASCRIPT_TOOL = tool("node", executables = ["node"], expose = ["bin", "lib"])
_VITEST_TOOL = tool("vitest", executables = ["vitest"])
_JEST_TOOL = tool("jest", executables = ["jest"])
_JAVASCRIPT_TEST_CONFIG = ["package.json", "package-lock.json", "pnpm-lock.yaml", "yarn.lock"]
_JAVASCRIPT_TEST_DEPENDENCIES = ["node_modules/**/*"]
# Entries inside a `node_modules` directory that are not installed packages:
# caches tools keep there by default, such as Vite's and Vitest's, which a
# run rewrites, and pnpm's install bookkeeping, which records install times
# and absolute checkout paths. Package names cannot start with a dot, so these
# never hide a package.
_JAVASCRIPT_NODE_MODULES_STATE = [".cache", ".vite", ".vite-temp", ".vitest-cache", ".modules.yaml", ".pnpm-workspace-state*.json"]

def _javascript_installed_inventory(ctx, directories):
    root = workspace_root() + ("/" + ctx["label"]["package"] if ctx["label"]["package"] else "")
    records = [_dependency_inventory_record(ctx, "javascript-installed.v1", complete = False)]
    pending = [(directory.rstrip("/") + "/" if directory not in ["", "."] else "") + "node_modules" for directory in directories if not directory.startswith("/") and ".." not in directory.split("/")]
    seen = {}
    read_bytes = 0
    for _ in range(4096):
        if not pending or read_bytes >= 4 * 1024 * 1024:
            break
        directory = pending.pop()
        if directory in seen:
            continue
        seen[directory] = True
        absolute = root + "/" + directory
        if not host_directory_exists(absolute) or host_symlink_target(absolute) or not host_path_is_within(absolute, root):
            continue
        for entry in host_read_dir(absolute, max_entries = 4096)["entries"]:
            if len(pending) >= 4096 or len(records) >= 4096 or read_bytes >= 4 * 1024 * 1024:
                break
            path = directory + "/" + entry
            source = root + "/" + path
            if host_symlink_target(source) or not host_directory_exists(source, no_follow = True):
                continue
            if entry in [".pnpm", ".bun"]:
                pending.extend([path + "/" + item + "/node_modules" for item in host_read_dir(source, max_entries = 4096 - len(pending))["entries"]])
                continue
            if entry.startswith("@"):
                pending.append(path)
                continue
            if entry.startswith("."):
                continue
            pending.append(path + "/node_modules")
            manifest = source + "/package.json"
            if not host_file_exists(manifest, no_follow = True):
                continue
            limit = min(1024 * 1024, 4 * 1024 * 1024 - read_bytes)
            text = host_file_read(manifest, capture_errors = True, optional = True, max_bytes = limit)["value"]
            if text == None:
                read_bytes += limit
                continue
            # Starlark counts characters; charge up to four UTF-8 bytes each.
            read_bytes += min(limit, 4 * len(text))
            decoded = json_decode(text, capture_errors = True)
            package = decoded.get("value")
            if type(package) != "dict" or type(package.get("name")) != "string" or not package["name"] or type(package.get("version")) != "string":
                continue
            record = _dependency_inventory_record(ctx, "javascript-installed.v1", "npm", package["name"], package["version"], source = "installed:" + ctx["label"]["package"] + "/" + path)
            records.append(_dependency_inventory_license(record, package.get("license"), "installed-package.json#license"))
    return {"attrs": {"_dependency_inventories": records}}

def _javascript_node_modules_state_excludes():
    out = []
    for prefix in ["node_modules/", "**/node_modules/"]:
        for name in _JAVASCRIPT_NODE_MODULES_STATE:
            out.extend([prefix + name, prefix + name + "/**/*"])
    return out

# Test runners never read these, and they differ between installs or
# checkouts: besides the state above, pnpm's `.bin` shims embed absolute
# paths. The runner is resolved through its package, not `.bin`.
_JAVASCRIPT_PACKAGE_MANAGER_STATE = _javascript_node_modules_state_excludes() + ["**/node_modules/.bin/**"]

def _javascript_attr(ctx, name, default):
    return _configured_attr(ctx, name, default)

def _javascript_node(ctx):
    requested = _javascript_attr(ctx, "node", "node")
    resolved = _resolve_host_executable(requested)
    if not resolved:
        fail(ctx["label"]["id"] + ": Node.js executable `" + requested + "` was not found")
    return resolved

def _javascript_stage_project(ctx, dependency, files, prepare_bins = True):
    files = _unique((dependency.get("javascript_sources") or []) + files)
    stage = ctx["build_dir"] + "/project"
    copy_path(
        dependency["javascript_root"],
        stage,
        kind = "tree",
        inputs = [dependency["javascript_root"]],
        identifier = ctx["label"]["id"] + ":stage-dependencies",
        source_files = _action_source_files([dependency["javascript_root"]]),
    )
    package = dependency["javascript_source_root"]
    prefix = package + "/" if package else ""
    tools = dependency.get("javascript_tools") or {}
    launcher = tools.get("staged_launcher")
    if launcher:
        source = prefix + launcher
        copy_path(
            source,
            stage + "/" + launcher,
            inputs = [source],
            identifier = ctx["label"]["id"] + ":stage-package-manager",
            source_files = _action_source_files([source]),
        )
    for source in files:
        relative = source[len(prefix):] if prefix and source.startswith(prefix) else source
        if relative == ".yarn/install-state.gz" and tools.get("name") == "yarn" and tools.get("version") and not tools["version"].startswith("1."):
            continue
        if launcher and relative == launcher:
            if workspace_root() + "/" + source != tools["executable"]:
                fail(ctx["label"]["id"] + ": " + source + " would overwrite the staged package manager executable")
            continue
        copy_path(
            source,
            stage + "/" + relative,
            inputs = [source],
            identifier = ctx["label"]["id"] + ":stage:" + relative,
            source_files = _action_source_files([source]),
        )
    if prepare_bins:
        _javascript_prepare_workspace_bins(ctx, dependency, stage)
    return stage

def _javascript_prepare_workspace_bins(ctx, dependency, stage, products = []):
    bins = dependency.get("javascript_workspace_bins") or []
    if bins:
        node = _javascript_node(ctx)
        bins = [file for file in bins if not any([file == product or file.startswith(product + "/") for product in products])]
    if bins:
        run_action(
            argv = [node, "-e", '''const fs = require('fs'), path = require('path');
const root = fs.realpathSync(process.argv[1]);
for (const file of process.argv.slice(2)) {
  const staged = path.join(root, file);
  if (!fs.existsSync(staged)) throw Error('Missing staged workspace bin: ' + file + '. Declare its build product and list the producing build as a prerequisite.');
  const target = fs.realpathSync(staged);
  if (!target.startsWith(root + path.sep)) throw Error('Workspace bin escapes staged project: ' + file);
  fs.chmodSync(target, 0o755);
}''', execution_path(stage)] + bins,
            inputs = [stage],
            outputs = [stage],
            toolchain_identity = "struo.javascript.workspace-bins.v1\x00" + node + "\x00" + host_command([node, "--version"]).strip(),
            identifier = ctx["label"]["id"] + ":workspace-bins",
        )

def _javascript_build_runner_source():
    return """const { spawnSync } = require('node:child_process');
const { mkdtempSync, rmSync } = require('node:fs');
const { tmpdir } = require('node:os');
const { join } = require('node:path');
const dir = mkdtempSync(join(tmpdir(), 'struo-js-'));
let result;
try {
  result = spawnSync(process.argv[2], process.argv.slice(3), {
    stdio: 'inherit',
    env: { ...process.env, TMPDIR: dir, TEMP: dir, TMP: dir },
  });
} finally {
  try {
    rmSync(dir, { recursive: true, force: true });
  } catch (error) {
    console.warn(`Could not remove Struo temporary directory ${dir}: ${error.message}`);
  }
}
if (result.error) throw result.error;
if (result.signal) process.kill(process.pid, result.signal);
process.exitCode = result.status ?? 1;
"""

def _javascript_suite_info(ctx, suite, files, command = None):
    target = ctx["label"]["id"]
    test_dir = _test_output_dir(ctx)
    return {
        "label_id": target, "target_kind": suite + "_test", "affected_inputs": files,
        "test_info": {
            "schema": "struo.test_info.v1", "target": target,
            "runner": {"type": suite, "display_name": suite, "metadata": {"unit": "suite"}},
            "command": command or {"argv": [suite, "run", "test"], "env": {}, "cwd": ctx["label"]["package"] or "."},
            "outputs": {"results": test_dir + "/test_results.json", "logs": [test_dir + "/" + suite + ".log"], "native_results": [], "coverage": []},
            "listing": {"supported": False, "strategy": "unsupported"},
            "filtering": {"case_filtering": "unsupported"},
            "sharding": {"supported": False, "granularity": "target"},
            "retries": {"supported": False, "default_attempts": 1},
            "execution": {"cacheable": True, "run_from_workspace_root": True},
            "labels": [], "metadata": {},
        },
    }

def _javascript_build_impl(ctx, suite = "", target_kind = "javascript_build", pnpm_manifest = None):
    dependencies = [dep for dep in ctx["deps"] if dep.get("javascript_dependency_set")]
    if len(dependencies) != 1:
        fail(ctx["label"]["id"] + ": expected exactly one javascript_dependency_set dependency")
    dependency = dependencies[0]
    package_dir = _javascript_attr(ctx, "package_dir", ".")
    outputs = _javascript_attr(ctx, "outputs", [])
    for path in [package_dir] + outputs:
        if not path or path.startswith("/") or "\\" in path or ":" in path or ".." in path.split("/"):
            fail(ctx["label"]["id"] + ": package_dir and outputs must be relative paths inside the staged workspace")
    if (not outputs and not suite) or [path for path in outputs if "." in path.split("/") or "" in path.split("/")]:
        fail(ctx["label"]["id"] + ": outputs must name build products, not the workspace root")
    tools = dependency["javascript_tools"]
    if not tools["executable"]:
        fail(ctx["label"]["id"] + ": package manager `" + tools["name"] + "` was not found")
    launcher = tools.get("staged_launcher")
    node = _javascript_node(ctx)
    version_argv = [node, tools["executable"], "--version"] if launcher else [tools["executable"]] + (["--ignore-workspace"] if tools.get("ignore_workspace", False) else []) + ["--version"]
    plain_pnpm = pnpm_manifest != None
    pnpm_env = {}
    manager_content = ""
    if plain_pnpm:
        if (pnpm_manifest.get("devEngines") or {}).get("packageManager"):
            _diagnostic_fail("pnpm.tool_policy", "script", "devEngines.packageManager can synchronize pnpm's environment lock before running a script.", ["Pin the installed CLI with packageManager instead"])
        manager = host_path_canonicalize(tools["executable"])
        distribution = _parent_dir(_parent_dir(manager))
        entries = [manager, node]
        if _basename(_parent_dir(manager)) == "bin" and _basename(manager) in ["pnpm.cjs", "pnpm.mjs", "pnpm.js"]:
            entries.extend([distribution + "/" + path for path in ["bin/pnpm.mjs", "dist/pnpm.cjs", "dist/pnpm.mjs", "dist/pnpm.js"] if host_file_exists(distribution + "/" + path)])
        manager_content = "\x00" + "\x00".join([host_file_sha256(path) for path in _unique(entries)])
        pnpm_env["COREPACK_ENABLE_NETWORK"] = "0"
        # We check the pin below. Even `error` lets pnpm sync its own
        # distribution into the staged lockfile before running the script.
        for prefix in ["npm_config_", "pnpm_config_"]:
            pnpm_env.update({prefix + "manage_package_manager_versions": "false", prefix + "pm_on_fail": "ignore"})
    manager_version = tools.get("version") or host_command(version_argv, env = pnpm_env, cwd = "/" if plain_pnpm else workspace_root() + "/" + dependency["javascript_source_root"]).strip()
    if plain_pnpm:
        pin = (pnpm_manifest.get("packageManager") or "").split("+", 1)[0]
        if pin and pin != "pnpm@" + manager_version:
            _diagnostic_fail("pnpm.tool_version", "script", "The installed pnpm version is " + manager_version + ", but this workspace declares `" + pin + "`.", ["Install the pinned pnpm version and put it on PATH"])
    tools = dict(tools, version = manager_version)
    dependency = dict(dependency, javascript_tools = tools)
    yarn_berry = tools["name"] == "yarn" and tools.get("version") and not tools["version"].startswith("1.")
    if launcher:
        for output in outputs:
            if output == launcher or launcher.startswith(output + "/") or output.startswith(launcher + "/"):
                fail(ctx["label"]["id"] + ": output `" + output + "` overlaps the staged package manager executable")
    excludes = _javascript_attr(ctx, "srcs_exclude", [])
    ignore_symlinks = _javascript_attr(ctx, "ignore_source_symlinks", False)
    sources = glob(ctx["srcs"], exclude = excludes, ignore_symlinks = True) if ignore_symlinks else glob(ctx["srcs"], exclude = excludes)
    files = _unique(sources + _file_globs(_javascript_attr(ctx, "data", []), exclude = excludes, ignore_symlinks = ignore_symlinks))
    stage = _javascript_stage_project(ctx, dependency, files, prepare_bins = False)
    installation = dependency.get("installation") or dependency["label_id"]
    staged_products = {}
    for dep in ctx["deps"]:
        for relative, product in (dep.get("workspace_products") or {}).items():
            if dep.get("installation") != installation:
                fail(ctx["label"]["id"] + ": dependency products must use the same workspace installation")
            protected = outputs + list(staged_products.keys()) + ([launcher] if launcher else [])
            if any([relative == path or relative.startswith(path + "/") or path.startswith(relative + "/") for path in protected]):
                fail(ctx["label"]["id"] + ": overlapping dependency product: " + relative)
            staged_products[relative] = product
            copy_path(product, stage + "/" + relative, identifier = ctx["label"]["id"] + ":stage-product:" + relative)
    _javascript_prepare_workspace_bins(ctx, dependency, stage, products = outputs if plain_pnpm else [])
    executable = execution_path(stage + "/" + launcher) if launcher else tools["executable"]
    node_version = host_command([node, "--version"], cwd = workspace_root() + "/" + ctx["label"]["package"]).strip()
    home = ctx["scratch_dir"] + "/home"
    products = [stage + "/" + path for path in outputs]
    env = {
        "CI": "1",
        "HOME": execution_path(home),
        "PATH": _parent_dir(node) + ":" + _parent_dir(executable) + ":/usr/bin:/bin",
    }
    if tools["name"] == "pnpm":
        # The dependency target already installed this tree and leaves out
        # pnpm's install state, which `run` and `exec` would otherwise check
        # and answer with a fresh install. pnpm sets the same opt-out, under
        # its pnpm 10 and pnpm 11 names, for the scripts it runs itself.
        env["npm_config_verify_deps_before_run"] = "false"
        env["pnpm_config_verify_deps_before_run"] = "false"
    env.update(_javascript_attr(ctx, "env", {}))
    env.update(pnpm_env)
    yarn_state = home + "/install-state.gz"
    if yarn_berry:
        # Berry can reconstruct project state from its lockfile. The separate
        # node_modules linker map must stay in the installed tree.
        env["YARN_INSTALL_STATE_PATH"] = execution_path(yarn_state)
        env["YARN_NODE_LINKER"] = "node-modules"
    args = _javascript_attr(ctx, "args", [])
    script = _javascript_attr(ctx, "script", "")
    command = _javascript_attr(ctx, "command", "")
    if bool(script) == bool(command):
        fail(ctx["label"]["id"] + ": set exactly one of `script`, a package.json script, or `command`, an installed package binary such as `expo`")
    argv = [node, executable] if launcher else [executable]
    if tools["name"] == "pnpm" and tools.get("ignore_workspace", False):
        argv.append("--ignore-workspace")
    if script:
        argv.extend(["run", script])
        if args and tools["name"] == "npm":
            argv.append("--")
    elif tools["name"] == "npm":
        # `--no` refuses to download a binary the lockfile did not install.
        argv.extend(["exec", "--no", "--", command])
    elif tools["name"] == "pnpm":
        argv.extend(["exec", command])
    elif tools["name"] == "yarn" and not tools.get("version", "").startswith("1."):
        argv.extend(["run", "--binaries-only", command])
    else:
        # Yarn 1 and Bun run installed binaries through `run`, where a
        # package.json script of the same name takes precedence.
        argv.extend(["run", command])
    argv.extend(args)
    inputs = [stage]
    # On Windows the executor cancels only the leader, so keep it as the package manager.
    if host_os() != "windows" and not any([name in env for name in ["TMPDIR", "TEMP", "TMP"]]):
        runner = ctx["scratch_dir"] + "/run-javascript-build.cjs"
        write_path(runner, _javascript_build_runner_source())
        inputs.append(runner)
        argv = [node, execution_path(runner)] + argv
    cwd = stage + "/" + package_dir
    provider = {"label_id": ctx["label"]["id"], "target_kind": target_kind, "products": products, "installation": installation, "workspace_products": {output: products[index] for index, output in enumerate(outputs)} if _javascript_attr(ctx, "export_products", False) else {}}
    action_outputs = list(products)
    if suite:
        test_dir = _test_output_dir(ctx)
        results = test_dir + "/test_results.json"
        log = test_dir + "/" + suite + ".log"
        target = ctx["label"]["id"]
        argv = [node, "-e", _JAVASCRIPT_RUN_SUITE, execution_path(results), execution_path(log), log, target, suite] + argv
        action_outputs.extend([results, log])
        provider.update(_javascript_suite_info(ctx, suite, files, {"argv": argv, "env": env, "cwd": cwd}))
    run_action(
        display_name = ("Test JavaScript package · " if suite else "Build JavaScript package · ") + ctx["label"]["name"],
        source_files = _action_source_files(files),
        argv = argv,
        inputs = inputs,
        outputs = action_outputs,
        clean_paths = action_outputs + ([yarn_state] if yarn_berry else []),
        create_dirs = [home],
        cwd = cwd,
        env = env,
        toolchain_identity = tools["identity"] + "\x00" + manager_version + "\x00build-node\x00" + node + "\x00" + node_version + manager_content,
        identifier = ctx["label"]["id"] + ":javascript-build",
    )
    return provider

_JAVASCRIPT_RUN_SUITE = '''
const fs = require('node:fs'), path = require('node:path');
const { spawnSync } = require('node:child_process');
const [results, log, logArtifact, target, runner, command, ...args] = process.argv.slice(1);
fs.mkdirSync(path.dirname(results), { recursive: true });
const fd = fs.openSync(log, 'w');
const started = performance.now();
const child = spawnSync(command, args, { stdio: ['ignore', fd, fd] });
if (child.error) fs.writeSync(fd, String(child.error) + '\\n');
fs.closeSync(fd);
const passed = child.status === 0;
const status = passed ? 'passed' : 'failed';
fs.writeFileSync(results, JSON.stringify({
  schema: 'struo.test_results.v1', target, status,
  runner: { type: runner, metadata: { unit: 'suite' } },
  summary: { total: 1, passed: Number(passed), failed: Number(!passed), skipped: 0, flaky: 0 },
  cases: [{ id: target + '::suite', name: target, suite: target, status,
    attempts: [{ status, duration_ms: Math.round(performance.now() - started) }],
    runner_metadata: { unit: 'suite' } }],
  artifacts: { logs: [logArtifact], native_results: [] },
}));
if (child.signal) process.kill(process.pid, child.signal);
process.exitCode = child.status ?? 1;
'''

def _javascript_build_attrs():
    return [
        attr("script", "string", default = "\"\"", docs = "Package script passed to the locked dependency set's package manager with `run`. Set exactly one of `script` and `command`.", configurable = False),
        attr("command", "string", default = "\"\"", docs = "Installed package binary, such as `expo`, run through the package manager: `npm exec --no --`, `pnpm exec`, or `run` for Yarn and Bun. Set exactly one of `script` and `command`.", configurable = False),
        attr("package_dir", "string", default = "\".\"", docs = "Workspace-relative package directory used as the working directory.", configurable = False),
        attr("outputs", "list<string>", required = True, docs = "Build product paths relative to the staged workspace root, not package_dir.", configurable = False),
        attr("export_products", "bool", default = "false", docs = "Export declared products for staging by builds sharing this installation.", configurable = False),
        attr("data", "list<string>", default = "[]", docs = "Optional source overlays such as configuration files and build scripts.", configurable = False),
        attr("srcs_exclude", "list<string>", default = "[]", docs = "Package-relative exclusions for source and data overlays.", configurable = False),
        attr("ignore_source_symlinks", "bool", default = "false", docs = "Skip symbolic links from source and data overlays rather than copying their targets.", configurable = False),
        attr("args", "list<string>", default = "[]", docs = "Additional script or command arguments.", configurable = True),
        attr("env", "map<string,string>", default = "{}", docs = "Explicit non-secret build environment.", configurable = True),
        attr("node", "string", default = "\"node\"", docs = "Node.js executable.", configurable = False),
    ]

javascript_build = target_kind(
    docs = "Runs a package manager script in a private copy of a locked JavaScript workspace and caches its declared build products.",
    attrs = _javascript_build_attrs(),
    deps = [dep("deps", ["javascript_dependency_set", "javascript_build"], "One locked workspace installation, optionally followed by builds in that workspace whose products are staged.", min_count = 1)],
    providers = ["javascript_build"],
    verbs = [verb("build", ["default", "products"])],
    tools = [_JAVASCRIPT_TOOL],
    examples = [
        example("javascript-locked-package", name = "Locked JavaScript package", use_when = "Build a CLI or library from a package script without React Native."),
        example("react-native-application-minimal", name = "JavaScript library declarations", use_when = "Build a TypeScript library alongside a React Native application.", platforms = ["macos"]),
    ],
    impl = _javascript_build_impl,
)

def _javascript_env(ctx, test_dir, node):
    env = {"HOME": execution_path(test_dir + "/home"), "CI": "1"}
    node_dir = _parent_dir(node)
    if node_dir:
        env["PATH"] = node_dir
    for name in _javascript_attr(ctx, "env_inherit", []):
        value = host_env(name)
        if value:
            env[name] = value
    for name, value in _javascript_attr(ctx, "env", {}).items():
        env[name] = value
    return env

def _javascript_installed_package_entry(resolved, default):
    normalized = resolved.replace("\\", "/")
    bin_dir = _parent_dir(normalized)
    node_modules_dir = _parent_dir(bin_dir)
    prefix = "node_modules/"
    if not bin_dir.endswith("/.bin") or not default.startswith(prefix):
        return ""
    return _resolve_host_executable(node_modules_dir + "/" + default[len(prefix):])

def _javascript_runner(ctx, runner_type, default):
    requested = ctx["attr"].get("runner")
    if requested:
        if "/" not in requested and "\\" not in requested:
            resolved = _resolve_host_executable(requested)
            if resolved:
                return (resolved, False, False)
        absolute = requested.startswith("/") or (len(requested) > 2 and requested[1] == ":" and (requested[2] == "/" or requested[2] == "\\"))
        package_path = requested if absolute else _package_relative(ctx, requested)
        resolved = _resolve_host_executable(package_path)
        if not resolved:
            fail(ctx["label"]["id"] + ": " + runner_type + " runner `" + requested + "` was not found")
        installed_entry = _javascript_installed_package_entry(resolved, default)
        if installed_entry:
            return (installed_entry, installed_entry.endswith(".js") or installed_entry.endswith(".mjs"), False)
        return (resolved if absolute else package_path, requested.endswith(".js") or requested.endswith(".mjs"), not absolute)

    package_path = _package_relative(ctx, default)
    if _resolve_host_executable(package_path):
        return (package_path, True, True)
    resolved = _resolve_host_executable(runner_type)
    if resolved:
        installed_entry = _javascript_installed_package_entry(resolved, default)
        if installed_entry:
            return (installed_entry, installed_entry.endswith(".js") or installed_entry.endswith(".mjs"), False)
        return (resolved, False, False)
    fail(ctx["label"]["id"] + ": " + runner_type + " runner was not found; install it in the workspace or make `" + runner_type + "` available on PATH")

def _javascript_discovery_inputs(ctx):
    excludes = _javascript_attr(ctx, "srcs_exclude", [])
    config_excludes = excludes if _javascript_attr(ctx, "_native_discovery", False) else []
    return _javascript_stable_inputs(_unique(glob(ctx["srcs"], exclude = excludes) + _file_globs(_javascript_attr(ctx, "config", _JAVASCRIPT_TEST_CONFIG), exclude = config_excludes) + _file_globs(_javascript_attr(ctx, "data", []), exclude = excludes)))

def _javascript_test_inputs(ctx, runner, runner_is_workspace_input, discovery_inputs):
    runner_inputs = glob([runner]) if runner_is_workspace_input else []
    return _javascript_stable_inputs(_unique(discovery_inputs + _file_globs(_javascript_attr(ctx, "dependencies", _JAVASCRIPT_TEST_DEPENDENCIES), exclude = _JAVASCRIPT_PACKAGE_MANAGER_STATE) + runner_inputs))

def _javascript_test_adapter():
    return _javascript_coverage_adapter() + '''import { spawnSync } from "node:child_process"
import fs from "node:fs"
import { createRequire } from "node:module"
import path from "node:path"

const workspaceRoot = process.cwd()

function parseArgs(argv) {
  const options = { sources: [], units: [], runnerArgs: [], coverage_sources: [] }
  for (let index = 0; index < argv.length; index += 1) {
    const argument = argv[index]
    if (argument === "--struo-inventory") { options.inventory = true; continue }
    if (argument === "--") {
      options.runnerArgs = argv.slice(index + 1)
      break
    }
    const key = argument.replace(/^--struo-/, "").replaceAll("-", "_")
    const value = argv[index + 1]
    index += 1
    if (key === "source") options.sources.push(value)
    else if (key === "test_unit") options.units.push(value)
    else if (key === "coverage_source") options.coverage_sources.push(value)
    else options[key] = value
  }
  return options
}

function escapePattern(value) {
  const special = "^$.*+?()[]{}|"
  return [...value].map(character =>
    special.includes(character) || character.charCodeAt(0) === 92
      ? String.fromCharCode(92) + character
      : character
  ).join("")
}

function decodeUnits(options) {
  const prefix = options.target + "::"
  return options.units.map(unit => {
    if (!unit.startsWith(prefix)) throw new Error("test unit does not belong to target: " + unit)
    const decoded = JSON.parse(decodeURIComponent(unit.slice(prefix.length)))
    if (!Array.isArray(decoded) || decoded.length !== 2) throw new Error("invalid test unit: " + unit)
    return { file: decoded[0], name: decoded[1] }
  })
}

function normalizedStatus(status) {
  if (status === "passed") return "passed"
  if (["pending", "todo", "disabled", "skipped"].includes(status)) return "skipped"
  return "failed"
}

const ANSI_ESCAPE = new RegExp(String.fromCharCode(27) + "[[][0-9;]*m", "g")

function attemptFor(status, assertion) {
  const attempt = { status }
  if (status !== "skipped" && Number.isFinite(assertion.duration) && assertion.duration >= 0) {
    attempt.duration_ms = Math.round(assertion.duration)
  }
  const messages = (assertion.failureMessages || []).filter(message => typeof message === "string" && message.length)
  if (status === "failed" && messages.length) {
    const message = messages.join(String.fromCharCode(10)).replace(ANSI_ESCAPE, "")
    const prefix = []
    for (const character of message) {
      prefix.push(character)
      if (prefix.length === 4000) break
    }
    attempt.failure = { message: prefix.join("") }
  }
  return attempt
}

function relativeFile(value) {
  const relative = path.relative(workspaceRoot, path.resolve(value))
  return relative.split(path.sep).join("/")
}

// Jest indexes every file below its roots, including package copies Struo
// stages under `.struo`, and a command-line ignore list replaces the
// configured one. When the runner is Jest's own entry point, resolve its
// configuration the way jest-cli does and pass the configured ignores along
// with Struo's state directory. A wrapper runner or a multi-project
// configuration whose projects ignore different paths cannot be expressed as
// one command-line list, so those keep their own configuration.
async function jestIgnoreArgs(options) {
  const runner = fs.realpathSync(options.runner).split(path.sep).join("/")
  if (!/\/(jest|jest-cli)\/bin\/jest\.js$/.test(runner)) return []
  let configs
  try {
    const fromCli = createRequire(createRequire(runner).resolve("jest-cli"))
    const argv = await fromCli("yargs")(options.runnerArgs).options(fromCli("jest-cli").yargsOptions).argv
    const projects = argv.projects?.length ? argv.projects : [process.cwd()]
    ;({ configs } = await fromCli("jest-config").readConfigs(argv, projects))
  } catch (error) {
    console.error("struo: could not read the Jest configuration, so Struo's state directory stays visible to Jest: " + (error instanceof Error ? error.message : String(error)))
    return []
  }
  const configured = configs.map(config => config.modulePathIgnorePatterns || [])
  if (configs.length > 1 && configured.some(patterns => patterns.length)) {
    console.error("struo: Jest projects configure their own modulePathIgnorePatterns, so Struo's state directory stays visible to Jest")
    return []
  }
  const patterns = new Set(configured.flat())
  patterns.add("^" + escapePattern(path.join(workspaceRoot, ".struo") + path.sep))
  return [...patterns].map(pattern => "--modulePathIgnorePatterns=" + pattern)
}

async function main() {
  const options = parseArgs(process.argv.slice(2))
  if (options.cwd) {
    for (const key of ['results', 'native_results', 'coverage_hook']) {
      if (options[key]) options[key] = path.resolve(options[key])
    }
    options.sources = options.sources.map(file => path.resolve(file))
    if (options.runner_via_node === "true") options.runner = path.resolve(options.runner)
    const sources = options.coverage_sources.map(file => path.resolve(file))
    process.chdir(options.cwd)
    options.coverage_sources = sources.map(file => path.relative(process.cwd(), file))
  }
  if (options.inventory) fs.rmSync(options.results, { force: true })
  if (options.unit === "suite" && options.units.length) throw new Error("suite units do not support test-unit filtering")
  const units = decodeUnits(options)
  const files = units.length ? [...new Set(units.map(unit => options.cwd ? path.resolve(workspaceRoot, unit.file) : unit.file))] : options.sources
  const names = units.map(unit => unit.name)
  const namePattern = options.inventory ? "(?!)" : names.length ? "^(?:" + names.map(escapePattern).join("|") + ")$" : null
  let runnerArgs
  if (options.runner_type === "vitest") {
    runnerArgs = ["run", ...options.runnerArgs, "--no-cache", "--reporter=json", "--outputFile=" + options.native_results, ...files]
    if (namePattern) runnerArgs.push("--testNamePattern", namePattern)
  } else {
    runnerArgs = [...options.runnerArgs, ...await jestIgnoreArgs(options), "--no-cache", "--runInBand", "--json", "--outputFile=" + options.native_results, ...(files.length ? ["--runTestsByPath", ...files] : [])]
    if (namePattern) runnerArgs.push("--testNamePattern", namePattern)
  }
  const command = options.runner_via_node === "true" ? process.execPath : options.runner
  const coverage = coverageConfiguration(options, runnerArgs)
  const args = options.runner_via_node === "true" ? [options.runner, ...runnerArgs] : runnerArgs
  const started = performance.now()
  fs.rmSync(options.native_results, { force: true })
  const execution = spawnSync(command, args, { stdio: "inherit", env: coverage.env })
  if (execution.error) throw execution.error
  const exitCode = execution.status ?? 1
  let native = { testResults: [] }
  if (fs.existsSync(options.native_results)) {
    native = JSON.parse(fs.readFileSync(options.native_results, "utf8"))
  } else {
    fs.writeFileSync(options.native_results, JSON.stringify(native, null, 2))
  }
  const cases = []
  const identifiers = new Set()
  const requested = options.units.length ? new Set(options.units) : null
  let duplicates = false
  for (const suite of (options.unit === "suite" ? [] : native.testResults || [])) {
    const file = relativeFile(suite.name || "unknown")
    for (const assertion of suite.assertionResults || []) {
      const fullName = assertion.fullName || [...(assertion.ancestorTitles || []), assertion.title].join(" ")
      const identifier = options.target + "::" + encodeURIComponent(JSON.stringify([file, fullName]))
      if (identifiers.has(identifier)) {
        duplicates = true
        continue
      }
      identifiers.add(identifier)
      const status = normalizedStatus(assertion.status)
      if (requested && !requested.has(identifier)) {
        if (status !== "skipped") throw new Error("runner executed an unrequested test unit")
        continue
      }
      const suiteName = (assertion.ancestorTitles || []).join(" > ") || file
      if (options.inventory) {
        if (!Array.isArray(assertion.failureMessages || [])) throw new Error("runner assertion failureMessages must be an array")
        cases.push(identifier)
        continue
      }
      cases.push({
        id: identifier,
        name: assertion.title || fullName,
        suite: suiteName,
        file,
        status,
        attempts: [attemptFor(status, assertion)],
        runner_metadata: { full_name: fullName, duration_ms: assertion.duration ?? null },
      })
    }
  }
  if (duplicates && units.length) {
    throw new Error("selected full test names are ambiguous; run the whole target without test-unit filters")
  }
  if (options.inventory) {
    if (exitCode !== 0 || duplicates || !cases.length || native.success === false) return exitCode || 2
    fs.writeFileSync(options.results, JSON.stringify({ schema: 'struo.test_inventory.v1', target: options.target, units: cases.sort() }))
    return 0
  }
  const suiteUnit = options.unit === "suite" || duplicates
  const metadata = {}
  if (suiteUnit) {
    cases.length = 0
    const nativeSummary = { total: 0, passed: 0, failed: 0, skipped: 0 }
    for (const suite of native.testResults || []) {
      for (const assertion of suite.assertionResults || []) {
        nativeSummary.total += 1
        nativeSummary[normalizedStatus(assertion.status)] += 1
      }
    }
    const status = exitCode === 0 && native.success !== false && nativeSummary.failed === 0 && !(native.testResults || []).some(suite => suite.status === "failed") ? "passed" : "failed"
    const attempt = { status, duration_ms: Math.round(performance.now() - started) }
    if (status === "failed") attempt.failure = { message: "Native test suite failed; see the native results and runner log" }
    metadata.unit = "suite"
    if (duplicates) metadata.selection_reason = "duplicate full test names cannot be filtered exactly"
    metadata.native_summary = nativeSummary
    cases.push({
      id: options.target + "::suite",
      name: options.target,
      suite: options.target,
      status,
      attempts: [attempt],
      runner_metadata: { unit: "suite" },
    })
  }
  const passed = cases.filter(item => item.status === "passed").length
  const failed = cases.filter(item => item.status === "failed").length
  const skipped = cases.filter(item => item.status === "skipped").length
  const status = suiteUnit ? cases[0].status : exitCode === 0 ? "passed" : "failed"
  const normalized = {
    schema: "struo.test_results.v1",
    target: options.target,
    runner: { type: options.runner_type, metadata },
    selection_supported: !suiteUnit,
    status,
    summary: { total: cases.length, passed, failed, skipped, flaky: 0 },
    cases,
    artifacts: {
      logs: [path.posix.join(path.posix.dirname(options.results), options.runner_type + ".log")],
      native_results: [options.native_results],
    },
  }
  attachCoverage(normalized, options, coverage)
  fs.writeFileSync(options.results, JSON.stringify(normalized, null, 2))
  return status === "passed" ? 0 : exitCode || 1
}

try {
  process.exitCode = await main()
} catch (error) {
  console.error(error instanceof Error ? error.stack : String(error))
  process.exitCode = 2
}
'''

def _javascript_test_info(ctx, runner_type, display_name, node, runner, adapter, results, log, native_results, test_dir):
    suite_unit = _javascript_attr(ctx, "unit", "case") == "suite"
    return {
        "schema": "struo.test_info.v1",
        "target": ctx["label"]["id"],
        "runner": {"type": runner_type, "display_name": display_name, "metadata": {}},
        "command": {"argv": [node, adapter], "env": _javascript_env(ctx, test_dir, node), "cwd": "."},
        "outputs": {"results": results, "logs": [log], "native_results": [native_results], "coverage": []},
        "listing": {"supported": not suite_unit, "strategy": "unsupported" if suite_unit else "normalized_results"},
        "filtering": {"case_filtering": "unsupported" if suite_unit else "runner_args"},
        "sharding": {"supported": not suite_unit, "granularity": "target" if suite_unit else _javascript_attr(ctx, "batching", "file")},
        "retries": {"supported": False, "default_attempts": 1},
        "execution": {"cacheable": not _javascript_attr(ctx, "coverage_per_test", False), "timeout_ms": _javascript_attr(ctx, "timeout_ms", None), "run_from_workspace_root": True},
        "labels": _javascript_attr(ctx, "labels", []),
        "metadata": {},
    }

def _javascript_test_impl(ctx, runner_type, display_name, default_runner, cwd = ".", env = {}, inputs = None, discovery_inputs = None):
    node = _javascript_node(ctx)
    runner, runner_via_node, runner_is_workspace_input = _javascript_runner(ctx, runner_type, default_runner)
    if discovery_inputs == None:
        discovery_inputs = _javascript_discovery_inputs(ctx)
    if inputs == None:
        inputs = _javascript_test_inputs(ctx, runner, runner_is_workspace_input, discovery_inputs)
    test_dir = _test_output_dir(ctx)
    results = test_dir + "/test_results.json"
    log = test_dir + "/" + runner_type + ".log"
    native_results = test_dir + "/" + runner_type + "-results.json"
    adapter = test_dir + "/struo_javascript_test_adapter.mjs"
    info = _javascript_test_info(ctx, runner_type, display_name, node, runner, adapter, results, log, native_results, test_dir)
    action_env = _javascript_env(ctx, test_dir, node)
    action_env.update(env)
    info["command"]["env"] = action_env
    provider = {"label_id": ctx["label"]["id"], "target_kind": runner_type + "_test", "affected_inputs": inputs, "test_discovery_inputs": discovery_inputs, "test_info": info}
    portable_env = _javascript_env(ctx, test_dir, "")
    runner_version_argv = ([node, runner] if runner_via_node else [runner]) + ["--version"]
    provider["portable_test_configuration"] = _portable_test_configuration(ctx, ["node", "runner"], [
        host_command([node, "--version"]).strip(),
        host_command(runner_version_argv, cwd = workspace_root()).strip() if runner_is_workspace_input else host_command(runner_version_argv).strip(),
    ], portable_env)
    measured = _javascript_attr(ctx, "coverage_per_test", False)
    coverage_sources = _file_globs(_javascript_attr(ctx, "coverage_sources", []))
    if measured:
        if _javascript_attr(ctx, "unit", "case") != "case":
            fail("coverage_per_test requires native case units")
        if not coverage_sources:
            fail("coverage_per_test requires nonempty coverage_sources")
        collector_version = " ".join(provider["portable_test_configuration"]["tools"])
        provider["affected_inputs"] = _unique(inputs + coverage_sources)
        provider["coverage_selection"] = {
            "inputs": inputs, "tool": "v8-istanbul", "tool_version": collector_version,
            "platform": host_command([node, "-p", "process.platform + '/' + process.arch"]).strip(),
            "configuration": {"instrumentation": coverage_sources, "runtime": provider["portable_test_configuration"]},
        }
    discovery = ctx["verb"] == "test-discovery"
    inventory = test_dir + "/inventory.json"
    provider["test_inventory"] = inventory
    if ctx["verb"] != "test" and not discovery:
        return provider
    write_path(adapter, _javascript_test_adapter())
    base = [node, adapter, "--struo-runner-type", runner_type, "--struo-runner", runner, "--struo-runner-via-node", "true" if runner_via_node else "false", "--struo-unit", _javascript_attr(ctx, "unit", "case"), "--struo-target", ctx["label"]["id"]]
    if cwd != ".":
        base.extend(["--struo-cwd", cwd])
    if not _javascript_attr(ctx, "_native_discovery", False):
        for source in glob(ctx["srcs"], exclude = _javascript_attr(ctx, "srcs_exclude", [])):
            base.extend(["--struo-source", source])
    argv = base + ["--struo-results", inventory if discovery or measured else results, "--struo-native-results", native_results]
    filters = (ctx.get("test") or {}).get("filters") or []
    for unit in ([] if discovery or measured else filters):
        argv.extend(["--struo-test-unit", unit])
    if discovery or measured:
        argv.append("--struo-inventory")
    argv.append("--")
    argv.extend(_javascript_attr(ctx, "args", []))
    version = host_command([node, "--version"]).strip()
    runner_version_argv = ([node, runner] if runner_via_node else [runner]) + ["--version"]
    runner_version = host_command(runner_version_argv, cwd = workspace_root()).strip() if runner_is_workspace_input else host_command(runner_version_argv).strip()
    run_action(
        display_name = "Run " + runner_type + " tests · " + ctx["label"]["name"],
        presentation = _action_metadata(context = [_action_context("javascript.runner", runner_type)]),
        source_files = _action_source_files(_unique(inputs + [adapter])),
        argv = argv,
        inputs = _unique(inputs + [adapter]),
        outputs = [inventory, log, native_results] if discovery or measured else [test_dir, results, log, native_results],
        clean_paths = [inventory, log, native_results] if discovery or measured else [results, log, native_results],
        create_dirs = [test_dir, test_dir + "/home"],
        env = action_env,
        stdout = log,
        stderr = log,
        cacheable = not discovery and not measured,
        toolchain_identity = "struo." + runner_type + ".v2\x00" + node + "\x00" + version + "\x00" + runner + "\x00" + runner_version,
        identifier = ctx["label"]["id"] + ":" + runner_type,
    )
    if measured and not discovery:
        hook = test_dir + "/struo_javascript_coverage.cjs"
        write_path(hook, _javascript_coverage_hook())
        isolated = base + ["--struo-coverage-hook", hook, "--struo-collector-version", collector_version]
        for source in coverage_sources:
            isolated.extend(["--struo-coverage-source", source])
        expand_actions(
            implementation = "isolated_test_coverage_plan", inputs = [inventory], outputs = [results],
            args = {"target": ctx["label"]["id"], "inventory": inventory, "directory": test_dir,
                    "argv": isolated, "inputs": _unique(inputs + coverage_sources + [adapter, hook]),
                    "env": action_env, "runner_args": ["--"] + _javascript_attr(ctx, "args", []),
                    "filters": filters, "output": results, "success_exit_codes": [0, 1, 2],
                    "identity": "struo.javascript.coverage.v1\x00" + content_sha256(_json_encode(provider["coverage_selection"]))},
        )
    return provider

def _vitest_impl(ctx):
    return _javascript_test_impl(ctx, "vitest", "Vitest", "node_modules/vitest/vitest.mjs")

def _jest_impl(ctx):
    cwd = (ctx["label"]["package"] or ".") if _javascript_attr(ctx, "_native_discovery", False) else "."
    return _javascript_test_impl(ctx, "jest", "Jest", "node_modules/jest/bin/jest.js", cwd = cwd)

def _javascript_test_attrs(runner, display_name):
    return [
        attr("node", "string", default = "\"node\"", docs = "Node.js executable name, absolute path, or workspace-relative path.", configurable = False),
        attr("runner", "string", default = "\"" + runner + "\"", docs = "Package-relative " + display_name + " entry point or executable. When omitted, Struo uses the package entry point when present, then searches PATH for the runner.", configurable = False),
        attr("config", "list<string>", default = "[\"package.json\", \"package-lock.json\", \"pnpm-lock.yaml\", \"yarn.lock\"]", docs = "Configuration and dependency inputs.", configurable = False),
        attr("dependencies", "list<string>", default = "[\"node_modules/**/*\"]", docs = "Installed runner and package files required during execution.", configurable = False),
        attr("data", "list<string>", default = "[]", docs = "Runtime data, setup, transform, snapshot, and runner package inputs.", configurable = False),
        attr("args", "list<string>", default = "[]", docs = "Additional runner arguments.", configurable = False),
        attr("coverage_per_test", "bool", default = "false", docs = "Measure each current exact case independently using native V8 coverage and Istanbul conversion for approximate selection.", configurable = False),
        attr("coverage_sources", "list<string>", default = "[]", docs = "Product JavaScript or TypeScript source globs to instrument, required for coverage_per_test.", configurable = False),
        attr("env", "map<string,string>", default = "{}", docs = "Environment variables for test execution.", configurable = True),
        attr("env_inherit", "list<string>", default = "[]", docs = "Host environment variables inherited by name.", configurable = False),
        attr("unit", "string", default = "\"case\"", docs = "Result unit: `case` uses unique file/full-name identities, falling back to a whole-target suite when an unfiltered run contains duplicates; `suite` always retains the complete native report as one target-level unit without case listing, filtering, or sharding.", configurable = False, allowed_values = ["case", "suite"]),
        attr("batching", "string", default = "\"file\"", docs = "Automatic batch granularity: `file`, `case`, or `target`.", configurable = False),
        attr("labels", "list<string>", default = "[]", docs = "Labels exposed through test discovery."),
        attr("timeout_ms", "int", docs = "Optional test timeout in milliseconds.", configurable = False),
    ]

vitest_test = target_kind(
    docs = "Runs Vitest suites through Struo with exact file and case filtering, normalized results, and automatic batching.",
    attrs = _javascript_test_attrs("node_modules/vitest/vitest.mjs", "Vitest"),
    deps = [dep("deps", [], "Targets whose inputs should affect this test suite.")],
    providers = ["struo_test_info"],
    verbs = [verb("test", ["default", "test_results", "logs"]), verb("test-discovery", ["test_inventory"])],
    tools = [_JAVASCRIPT_TOOL, _VITEST_TOOL],
    examples = [example("vitest-test-minimal", name = "Minimal Vitest suite", use_when = "You want JavaScript or TypeScript tests scheduled by file through Struo.")],
    impl = _vitest_impl,
)

jest_test = target_kind(
    docs = "Runs Jest suites through Struo with exact file and case filtering, normalized results, and automatic batching.",
    attrs = _javascript_test_attrs("node_modules/jest/bin/jest.js", "Jest") + [
        attr("_native_discovery", "bool", default = "false", docs = "Resolver-owned mode: run Jest's native file discovery from the owning package and treat sources as inputs, not a test allowlist.", configurable = False),
        attr("_affected_srcs", "list<string>", docs = "Resolver-owned affected input patterns used even when Jest is not installed.", configurable = False),
        attr("srcs_exclude", "list<string>", default = "[]", docs = "Package-relative paths to exclude from source and test data overlays and affected-test matching.", configurable = False),
    ],
    deps = [dep("deps", [], "Targets whose inputs should affect this test suite.")],
    providers = ["struo_test_info"],
    verbs = [verb("test", ["default", "test_results", "logs"]), verb("test-discovery", ["test_inventory"])],
    tools = [_JAVASCRIPT_TOOL, _JEST_TOOL],
    examples = [example("jest-test-minimal", name = "Minimal Jest suite", use_when = "You want JavaScript or TypeScript Jest tests scheduled by file through Struo.")],
    impl = _jest_impl,
)

def _node_test_adapter():
    return '''import fs from 'node:fs';
import path from 'node:path';
import { pipeline } from 'node:stream/promises';
import { run } from 'node:test';
import { tap } from 'node:test/reporters';

const [target, entry, cwd, results, log, report, loader] = process.argv.slice(2);
const entryPath = path.resolve(entry);
const resultsPath = path.resolve(results);
const reportPath = path.resolve(report);
process.chdir(cwd);
let summary;
// Passing an entry on the Node CLI would treat it as a glob.
const events = run({ files: [entryPath], isolation: 'process', execArgv: loader ? ['--import', loader] : [] });
events.on('test:summary', event => { if (!event.file) summary = event; });
await pipeline(events, tap, fs.createWriteStream(reportPath));
const counts = summary?.counts;
const passed = summary?.success === true;
fs.writeFileSync(resultsPath, JSON.stringify({
  schema: 'struo.test_results.v1', target, runner: { type: 'node', metadata: {} },
  status: passed ? 'passed' : 'failed', selection_supported: false,
  summary: {
    total: counts?.tests ?? 0, passed: counts?.passed ?? 0,
    failed: (counts?.failed ?? 0) + (counts?.cancelled ?? 0),
    skipped: (counts?.skipped ?? 0) + (counts?.todo ?? 0), flaky: 0,
  },
  cases: [], artifacts: { logs: [log], native_results: [report] },
}));
process.exitCode = passed ? 0 : 1;
'''

def _node_test_impl(ctx):
    target = ctx["label"]["id"]
    package = ctx["label"]["package"]
    entry = ctx["attr"]["entry"]
    source = package + "/" + entry if package else entry
    test_dir = _test_output_dir(ctx)
    adapter = test_dir + "/struo_node_test.mjs"
    results = test_dir + "/test_results.json"
    log = test_dir + "/node.log"
    report = test_dir + "/node.tap"
    entry_parts = entry.split("/")
    prefixes = [_glob_literal("/".join(entry_parts[:depth])) + "/" for depth in range(1, len(entry_parts))] + [""]
    if package:
        prefixes.extend(["../" * depth for depth in range(1, len(package.split("/")) + 1)])
    patterns = [prefix + pattern for prefix in prefixes for pattern in _JAVASCRIPT_TEST_CONFIG + _JAVASCRIPT_TEST_DEPENDENCIES]
    patterns.extend(_javascript_attr(ctx, "data", []))
    executing = ctx["verb"] == "test"
    node = _javascript_node(ctx) if executing else _javascript_attr(ctx, "node", "node")
    info = _javascript_test_info(ctx, "node", "Node.js test runner", node, node, adapter, results, log, report, test_dir)
    info["listing"] = {"supported": False, "strategy": "unsupported"}
    info["filtering"] = {"case_filtering": "unsupported"}
    info["sharding"] = {"supported": False, "granularity": "target"}
    info["execution"]["cacheable"] = False
    # The affected-input matcher interprets metacharacters as globs.
    source_pattern = _glob_literal(source)
    pattern_ctx = {"label": {"package": _glob_literal(package)}}
    affected_patterns = [_package_relative(pattern_ctx, pattern[2:] if pattern.startswith("./") else pattern) for pattern in patterns]
    provider = {"label_id": target, "target_kind": "node_test", "affected_input_patterns": [source_pattern] + affected_patterns, "test_info": info}
    argv = [node, adapter, target, source, package or ".", results, log, report]
    if ctx["attr"].get("tsx", False):
        argv.append("tsx")
    info["command"]["argv"] = argv
    if not executing:
        return provider
    if (ctx.get("test") or {}).get("filters"):
        fail(target + ": select the Node test file by target ID; case filtering is unsupported")
    if not host_file_exists(workspace_root() + "/" + source):
        fail(target + ": entry `" + source + "` is not a file")
    version = host_command([node, "--version"]).strip()
    if int(version[1:].split(".")[0]) < 24:
        fail(target + ": node_test requires Node.js 24 or later (found " + version + ")")
    timeout_ms = ctx["attr"].get("timeout_ms")
    inputs = _unique([source] + _javascript_stable_inputs(glob(ctx["srcs"]) + _file_globs(patterns, exclude = _JAVASCRIPT_PACKAGE_MANAGER_STATE)))
    write_path(adapter, _node_test_adapter())
    run_action(
        display_name = "Run Node tests · " + ctx["label"]["name"],
        presentation = _action_metadata(context = [_action_context("javascript.runner", "node")]),
        source_files = _action_source_files(inputs),
        argv = argv,
        inputs = _unique(inputs + [adapter]),
        outputs = [results, log, report],
        clean_paths = [results, log, report],
        create_dirs = [test_dir, test_dir + "/home"],
        env = info["command"]["env"],
        stdout = log,
        stderr = log,
        cacheable = False,
        success_exit_codes = [0, 1],
        identifier = target + ":node",
        **({"timeout_ms": timeout_ms} if timeout_ms != None else {})
    )
    return provider

node_test = target_kind(
    docs = "Runs one explicitly declared file with the built-in Node.js test runner. Select files by target, not by case name.",
    attrs = [
        attr("entry", "package_relative_path", required = True, docs = "One literal test entry path relative to the package. Use `srcs` or `data` to declare additional inputs.", configurable = False),
        attr("node", "string", default = "\"node\"", docs = "Node.js 24 or later executable name, absolute path, or workspace-relative path.", configurable = False),
        attr("tsx", "bool", default = "false", docs = "Load the package-local tsx registration module before executing the entry.", configurable = False),
        attr("data", "list<string>", default = "[]", docs = "Additional runtime input globs.", configurable = False),
        attr("env", "map<string,string>", default = "{}", docs = "Environment variables for test execution.", configurable = True),
        attr("labels", "list<string>", default = "[]", docs = "Labels exposed through test discovery."),
        attr("timeout_ms", "int", docs = "Optional test timeout in milliseconds.", configurable = False),
    ],
    deps = [dep("deps", [], "Targets whose inputs should affect this test file.")],
    providers = ["struo_test_info"],
    verbs = [verb("test", ["default", "test_results", "logs"])],
    tools = [_JAVASCRIPT_TOOL],
    examples = [example("node-test-minimal", name = "Minimal Node test file", use_when = "You want to schedule a file with Node's built-in test runner.")],
    impl = _node_test_impl,
)
