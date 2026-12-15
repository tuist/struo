_REACT_NATIVE_NODE_TOOL = tool("node", executables = ["node"])
_REACT_NATIVE_XCODE_TOOL = tool("xcodebuild", executables = ["xcodebuild"])
_REACT_NATIVE_BUNDLE_TOOL = tool("bundle", executables = ["bundle"])
_REACT_NATIVE_JAVA_TOOL = tool("java", executables = ["java"])
_REACT_NATIVE_ADB_TOOL = tool("adb", executables = ["adb"])

_REACT_NATIVE_LOCKFILES = {
    "npm": "package-lock.json",
    "pnpm": "pnpm-lock.yaml",
    "yarn": "yarn.lock",
    "bun": "bun.lock",
}

def _react_native_attr(ctx, name, default):
    return _configured_attr(ctx, name, default)

def _react_native_resolver_file(ctx, path, description):
    key = path[2:] if path.startswith("./") else path
    value = (ctx.get("files") or {}).get(key)
    if value == None:
        fail(ctx["label"]["id"] + ": " + description + " `" + path + "` must be included in resolver_inputs")
    return value

def _react_native_safe_name(value):
    out = []
    for ch in value.elems():
        code = ord(ch)
        alpha = (code >= ord("a") and code <= ord("z")) or (code >= ord("A") and code <= ord("Z"))
        digit = code >= ord("0") and code <= ord("9")
        if alpha or digit or ch == "-" or ch == ".":
            out.append(ch)
        elif ch == "_":
            out.append("_u")
        else:
            out.append("_x" + str(code) + "_")
    return "".join(out)

def _react_native_package_manager_from_lockfile(path):
    name = _basename(path)
    for manager, lockfile in _REACT_NATIVE_LOCKFILES.items():
        if name == lockfile:
            return manager
    return ""

def _react_native_package_manager(ctx, attrs, package_json):
    requested = attrs.get("package_manager") or "auto"
    lockfile = attrs.get("lockfile") or ""
    if requested != "auto" and requested not in _REACT_NATIVE_LOCKFILES:
        fail(ctx["label"]["id"] + ": package_manager must be `auto`, `npm`, `pnpm`, `yarn`, or `bun`")
    manager = requested if requested != "auto" else ""
    if not manager and lockfile:
        manager = _react_native_package_manager_from_lockfile(lockfile)
    package_manager_field = package_json.get("packageManager") or ""
    if not manager and package_manager_field:
        manager = package_manager_field.split("@")[0]
        if manager not in _REACT_NATIVE_LOCKFILES:
            fail(ctx["label"]["id"] + ": package.json packageManager must select npm, pnpm, Yarn, or Bun")
    if not manager:
        candidates = []
        files = ctx.get("files") or {}
        for candidate_manager, candidate_lockfile in _REACT_NATIVE_LOCKFILES.items():
            if files.get(candidate_lockfile) != None:
                candidates.append(candidate_manager)
        if len(candidates) != 1:
            fail(ctx["label"]["id"] + ": declare one supported lockfile or set package_manager and lockfile explicitly")
        manager = candidates[0]
    if not lockfile:
        lockfile = _REACT_NATIVE_LOCKFILES[manager]
    inferred = _react_native_package_manager_from_lockfile(lockfile)
    if inferred and inferred != manager:
        fail(ctx["label"]["id"] + ": lockfile `" + lockfile + "` does not match package manager `" + manager + "`")
    return {"manager": manager, "lockfile": lockfile}

def _react_native_ascii_digits(value):
    if not value:
        return False
    for ch in value.elems():
        if ch < "0" or ch > "9":
            return False
    return True

def _react_native_bundles_hermesc(version):
    parts = version.split("+")[0].split("-")[0].split(".")
    if len(parts) < 2 or not _react_native_ascii_digits(parts[0]) or not _react_native_ascii_digits(parts[1]):
        return False
    return int(parts[0]) == 0 and int(parts[1]) < 83

def _react_native_module_target_name(name, version):
    return "react-native-module-" + _react_native_safe_name(name + "@" + (version or "local"))

def _react_native_module_spec(module):
    name = module.get("name") or ""
    version = module.get("version") or ""
    platforms = module.get("platforms") or {}
    ios = platforms.get("ios") or {}
    android = platforms.get("android") or {}
    target_name = _react_native_module_target_name(name, version)
    return {
        "name": target_name,
        "kind": "react_native_module",
        "deps": [],
        "srcs": [],
        "attrs": {
            "module_name": name,
            "version": version,
            "source_root": module.get("root") or ("node_modules/" + name),
            "ios_podspec": ios.get("podspec") or "",
            "android_source_dir": android.get("source_dir") or "",
            "android_library_name": android.get("library_name") or "",
            "android_cmake_lists": android.get("cmake_lists") or "",
            "android_component_descriptors": android.get("component_descriptors") or [],
            "pure_cxx": android.get("pure_cxx") or False,
            "_react_native_locked": True,
        },
    }

def _javascript_locked_package(ctx):
    attrs = ctx.get("attrs") or {}
    package_json_path = attrs.get("package_json") or "package.json"
    npmrc_path = attrs.get("npmrc") or ""
    package_manager_files = attrs.get("package_manager_files") or []
    package_json = json_decode(_react_native_resolver_file(ctx, package_json_path, "JavaScript package manifest"))
    package_manager = _react_native_package_manager(ctx, attrs, package_json)
    manager = package_manager["manager"]
    lockfile_path = package_manager["lockfile"]
    lockfile = _react_native_resolver_file(ctx, lockfile_path, manager + " lockfile")
    for path in package_manager_files + ([npmrc_path] if npmrc_path else []):
        configuration = _react_native_resolver_file(ctx, path, "package manager configuration")
        _javascript_validate_configuration(ctx, path, configuration)
    return package_json, manager, lockfile_path, lockfile

def _react_native_dependencies_resolver(ctx):
    attrs = ctx.get("attrs") or {}
    unsupported = [name for name in ["allow_network", "install_args", "package_manager_executable", "package_manager_files", "npmrc", "node"] if name in attrs]
    if attrs.get("package_json", "package.json") != "package.json":
        unsupported.append("package_json")
    if unsupported:
        _diagnostic_fail("javascript.native_install_attribute", unsupported[0], "Graph-owned React Native dependencies do not execute native installers or accept native installation overrides: " + ", ".join(unsupported) + ".", ["Remove the native installation attributes; use the root package.json, native lockfile and supported registry/workspace configuration"])
    package_json, manager, lockfile_path, lockfile = _javascript_locked_package(ctx)
    graph_attrs = {"lockfile": lockfile_path}
    graph, model = _js_resolve_dependencies(dict(ctx, attrs = graph_attrs))
    member = attrs.get("member") or ""
    _js_check_path(ctx, member)
    if member not in model["importers"]:
        _diagnostic_fail("javascript.react_native_member", "member", "Unknown React Native workspace member `" + member + "`.", ["Select one of: " + ", ".join([path or "(root)" for path in sorted(model["importers"])])])
    root_deps = dict(model["importers"][""]["deps"])
    root_deps.update(model["importers"][member]["deps"])
    react_native_ref = root_deps.get("react-native") or ""
    react_native_node = model["nodes"].get(react_native_ref.removeprefix("node:")) or {}
    react_native_version = (model["packages"].get(react_native_node.get("package")) or {}).get("version") or ""
    if not react_native_version:
        _diagnostic_fail("javascript.react_native_package", "lockfile", "The root layout has no selected registry React Native package.", ["Declare react-native in the root package.json and regenerate the native lock"])
    hermes_ref = (react_native_node.get("deps") or {}).get("hermes-compiler") or root_deps.get("hermes-compiler") or ""
    hermes_node = model["nodes"].get(hermes_ref.removeprefix("node:")) or {}
    hermes_version = (model["packages"].get(hermes_node.get("package")) or {}).get("version") or ""
    if hermes_version in ["", "0.0.0"]:
        # Through React Native 0.82, `hermesc` ships in `react-native/sdks/hermesc`;
        # 0.82 also locks an empty `hermes-compiler@0.0.0` placeholder.
        if not _react_native_bundles_hermesc(react_native_version):
            fail(ctx["label"]["id"] + ": " + lockfile_path + " has no Hermes compiler paired with the locked React Native package")
        hermes_version = "react-native@" + react_native_version
    modules = []
    snapshot_path = (ctx.get("attrs") or {}).get("modules_snapshot") or ""
    if snapshot_path:
        snapshot = json_decode(_react_native_resolver_file(ctx, snapshot_path, "React Native module snapshot"))
        if snapshot.get("schema") != "struo.react_native.modules.v1":
            fail(ctx["label"]["id"] + ": React Native module snapshot must use schema `struo.react_native.modules.v1`")
        snapshot_version = snapshot.get("react_native_version") or ""
        if snapshot_version != react_native_version:
            fail(ctx["label"]["id"] + ": React Native module snapshot selects `" + snapshot_version + "`, but " + lockfile_path + " selects `" + react_native_version + "`")
        modules = snapshot.get("modules") or []

    targets = graph["targets"]
    if model["layout"] == "isolated":
        nodes, _ = _js_closure(model, member)
        public = {}
        for key in nodes:
            name = model["nodes"][key]["name"]
            if not name.startswith("@react-native/"):
                continue
            if name in public and public[name] != key:
                _diagnostic_fail("javascript.react_native_hoist", "lockfile", "React Native public layout has multiple dependency contexts for `" + name + "`.", ["Align the selected member's React Native package versions before building its native project"])
            public[name] = key
        layout = [target for target in targets if target["name"] == _js_member_target(member)][0]
        planned = {line.split("\t")[1]: True for line in layout["attrs"]["_plan"]}
        for name, key in sorted(public.items()):
            path = _js_join(member, "node_modules/" + name)
            if path not in planned:
                destination = "node_modules/.pnpm/" + _js_store_dir(key) + "/node_modules/" + name
                layout["attrs"]["_plan"].append("L\t" + path + "\t" + _js_relative(_js_dirname(path), destination))
    roots = [_js_member_target(member)]
    module_targets = []
    for module in modules:
        module_name = module.get("name") or ""
        if not module_name:
            fail(ctx["label"]["id"] + ": React Native module snapshot contains a module without a name")
        ref = root_deps.get(module_name) or ""
        node = model["nodes"].get(ref.removeprefix("node:")) or {}
        version = (model["packages"].get(node.get("package")) or {}).get("version") or ""
        if not version:
            _diagnostic_fail("javascript.react_native_module", "modules_snapshot", "Snapshotted native module `" + module_name + "` is not a selected root registry dependency.", ["Declare the module in the root manifest and regenerate the lock and native-module snapshot"])
        snapshot_module = dict(module)
        snapshot_module["version"] = version
        spec = _react_native_module_spec(snapshot_module)
        targets.append(spec)
        roots.append(spec["name"])
        module_targets.append(spec["name"])

    prefix = ctx["label"]["name"] + ".js."
    for target in targets:
        target["name"] = prefix + target["name"]
        target["deps"] = ["./" + prefix + dependency.removeprefix("./") for dependency in target.get("deps") or []]
        if target.get("dependencies"):
            target["dependencies"] = {role: ["./" + prefix + dependency.removeprefix("./") for dependency in dependencies] for role, dependencies in target["dependencies"].items()}
        target_attrs = target.get("attrs") or {}
        if "_plan" in target_attrs:
            plan = []
            for line in target_attrs["_plan"]:
                fields = line.split("\t")
                if fields[0] == "C":
                    fields[2] = prefix + fields[2]
                    if len(fields) == 5:
                        fields[3] = prefix + fields[3]
                    line = "\t".join(fields)
                plan.append(line)
            target_attrs["_plan"] = plan
    return {
        "targets": targets,
        "roots": [prefix + name for name in roots],
        "attrs": {
            "_react_native_resolved": True,
            "_package_manager": manager,
            "_lockfile": lockfile_path,
            "_react_native_version": react_native_version,
            "_hermes_version": hermes_version,
            "_react_native_module_targets": [prefix + name for name in module_targets],
        },
    }

def _react_native_tools(ctx):
    project_root = workspace_root() + "/" + _react_native_package_root(ctx)
    node_name = _react_native_attr(ctx, "node", "node")
    node = _resolve_host_executable(node_name)
    if not node:
        fail(ctx["label"]["id"] + ": Node.js executable `" + node_name + "` was not found")
    node_version = host_command([node, "--version"], cwd = project_root).strip()
    return {
        "node": node,
        "node_version": node_version,
        "identity": "struo.react-native.node.v1\x00" + node + "\x00" + node_version,
    }

def _react_native_path_env(tools, extra = []):
    dirs = []
    for path in [tools.get("node") or ""] + extra:
        parent = _parent_dir(path)
        if parent and parent not in dirs:
            dirs.append(parent)
    dirs.extend(["/usr/bin", "/bin"])
    return ":".join(dirs)

def _react_native_dependencies_impl(ctx):
    if not _react_native_attr(ctx, "_react_native_resolved", False):
        fail(ctx["label"]["id"] + ": react_native_dependencies must be expanded through its locked resolver")
    layouts = [dependency for dependency in ctx["deps"] if dependency.get("javascript_dependency_set")]
    if len(layouts) != 1:
        fail(ctx["label"]["id"] + ": expected exactly one graph-owned root dependency layout")
    return dict(layouts[0],
        label_id = ctx["label"]["id"],
        target_kind = "react_native_dependencies",
        package_json = _package_relative(ctx, _js_join(_react_native_attr(ctx, "member", ""), "package.json")),
        lockfile = _package_relative(ctx, _react_native_attr(ctx, "_lockfile", "")),
        package_manager = _react_native_attr(ctx, "_package_manager", ""),
        react_native_version = _react_native_attr(ctx, "_react_native_version", ""),
        hermes_version = _react_native_attr(ctx, "_hermes_version", ""),
        module_targets = _react_native_attr(ctx, "_react_native_module_targets", []),
        javascript_sources = _unique((layouts[0].get("javascript_sources") or []) + _javascript_stable_inputs(glob(ctx["srcs"]))),
        javascript_member = _react_native_attr(ctx, "member", ""),
        react_native_dependency_set = True,
    )

def _react_native_module_impl(ctx):
    if not _react_native_attr(ctx, "_react_native_locked", False):
        fail(ctx["label"]["id"] + ": react_native_module targets are generated by react_native_dependencies")
    return {
        "label_id": ctx["label"]["id"],
        "target_kind": "react_native_module",
        "module_name": _react_native_attr(ctx, "module_name", ""),
        "version": _react_native_attr(ctx, "version", ""),
        "source_root": _react_native_attr(ctx, "source_root", ""),
        "ios_podspec": _react_native_attr(ctx, "ios_podspec", ""),
        "android_source_dir": _react_native_attr(ctx, "android_source_dir", ""),
        "android_library_name": _react_native_attr(ctx, "android_library_name", ""),
        "android_cmake_lists": _react_native_attr(ctx, "android_cmake_lists", ""),
        "android_component_descriptors": _react_native_attr(ctx, "android_component_descriptors", []),
        "pure_cxx": _react_native_attr(ctx, "pure_cxx", False),
    }

def _react_native_dependency(ctx):
    found = []
    for dependency in ctx["deps"]:
        if dependency.get("react_native_dependency_set"):
            found.append(dependency)
    if len(found) != 1:
        fail(ctx["label"]["id"] + ": expected exactly one react_native_dependencies dependency")
    return found[0]

def _react_native_package_root(ctx):
    package = ctx["label"]["package"]
    return package if package else "."

def _react_native_relative_path(ctx, path):
    package = ctx["label"]["package"]
    prefix = package + "/" if package else ""
    if prefix and path.startswith(prefix):
        return path[len(prefix):]
    return path

def _react_native_stage_files(ctx, stage, files):
    for source in files:
        relative = _react_native_relative_path(ctx, source)
        copy_path(
            source,
            stage + "/" + relative,
            inputs = [source],
            identifier = ctx["label"]["id"] + ":stage:" + relative,
            source_files = _action_source_files([source]),
        )

def _react_native_source_files(ctx, default_excludes = []):
    excluded = {}
    for source in glob(default_excludes + _react_native_attr(ctx, "exclude_srcs", [])):
        excluded[source] = True
    return [source for source in glob(ctx["srcs"]) if source not in excluded]

def _react_native_stage_project(ctx, dependency, files):
    workspace = _javascript_stage_project(ctx, dependency, files)
    return workspace, _js_join(workspace, dependency.get("javascript_member") or "")

def _react_native_script_runner_source():
    return """const {spawnSync} = require('node:child_process');
const [specifier, ...args] = process.argv.slice(2);
const script = require.resolve(specifier, {paths: [process.cwd()]});
const result = spawnSync(process.execPath, [script, ...args], {stdio: 'inherit'});
if (result.error) throw result.error;
process.exit(result.status === null ? 1 : result.status);
"""

def _react_native_hermes_runner_source():
    return """const path = require("node:path");
const {spawnSync} = require("node:child_process");
const {createRequire} = require("node:module");
const reactNativeManifest = require.resolve("react-native/package.json", {paths: [process.cwd()]});
const requireFromReactNative = createRequire(reactNativeManifest);
const fs = require("node:fs");
let relative;
if (process.platform === "darwin") {
  relative = "hermesc/osx-bin/hermesc";
} else if (process.platform === "linux" && process.arch === "x64") {
  relative = "hermesc/linux64-bin/hermesc";
} else if (process.platform === "win32" && process.arch === "x64") {
  relative = "hermesc/win64-bin/hermesc.exe";
} else {
  throw new Error(`Hermes compilation is not supported on ${process.platform}/${process.arch}`);
}
// React Native 0.83 and later depend on `hermes-compiler`; earlier releases
// ship hermesc in `react-native/sdks`, where their Gradle plugin finds it.
const candidates = [];
try {
  candidates.push(path.join(path.dirname(requireFromReactNative.resolve("hermes-compiler/package.json")), relative));
} catch {}
candidates.push(path.join(path.dirname(reactNativeManifest), "sdks", relative));
const executable = candidates.find(candidate => fs.existsSync(candidate));
if (!executable) throw new Error(`hermesc was not found; looked in ${candidates.join(", ")}`);
const result = spawnSync(executable, process.argv.slice(2), {stdio: "inherit"});
if (result.error) throw result.error;
process.exit(result.status === null ? 1 : result.status);
"""

# React Native 0.86 dropped `@react-native-community/cli` from its dependencies,
# so `react-native/cli.js bundle` and `start` no longer exist in a default
# project. Run those commands from `@react-native/community-cli-plugin`, which
# `react-native` depends on, and parse their declared options like the CLI does.
def _react_native_command_runner_source():
    return """const path = require("node:path");
const {createRequire} = require("node:module");
const reactNativeManifest = require.resolve("react-native/package.json", {paths: [process.cwd()]});
const requireFromReactNative = createRequire(reactNativeManifest);
const [commandName, ...argv] = process.argv.slice(2);
const command = requireFromReactNative("@react-native/community-cli-plugin")[`${commandName}Command`];
if (!command) throw new Error(`@react-native/community-cli-plugin has no ${commandName} command`);
const camelCase = flag => flag.replace(/^--/, "").replace(/-([a-z])/g, (_, letter) => letter.toUpperCase());
const options = command.options.map(option => {
  const tokens = option.name.split(/[ ,]+/);
  const flags = tokens.filter(token => token.startsWith("--"));
  const value = tokens.find(token => token.startsWith("<") || token.startsWith("[")) || "";
  const negate = flags.every(flag => flag.startsWith("--no-"));
  const key = camelCase(flags[flags.length - 1].replace(/^--no-/, "--"));
  return {...option, flags, key, value, negate, default: option.default ?? (negate ? true : undefined)};
});
const args = {};
for (const option of options) {
  if (option.default !== undefined) args[option.key] = option.default;
}
const given = new Set();
for (let index = 0; index < argv.length; index++) {
  const [flag, inline] = argv[index].split(/=(.*)/s);
  const option = options.find(candidate => candidate.flags.includes(flag));
  if (!option) throw new Error(`Unknown ${commandName} option: ${flag}`);
  let value = inline ?? !option.negate;
  if (inline === undefined && (option.value.startsWith("<") || (option.value.startsWith("[") && index + 1 < argv.length && !argv[index + 1].startsWith("--")))) {
    value = argv[++index];
  }
  const previous = given.has(option.key) ? args[option.key] : undefined;
  args[option.key] = option.parse && typeof value === "string" ? option.parse(value, previous) : value;
  given.add(option.key);
}
const ctx = {
  root: process.cwd(),
  reactNativePath: path.dirname(reactNativeManifest),
  reactNativeVersion: require(reactNativeManifest).version,
  platforms: {ios: {}, android: {}},
};
command.func([], ctx, args).catch(error => {
  console.error(error);
  process.exit(1);
});
"""

def _react_native_bundle_impl(ctx):
    tools = _react_native_tools(ctx)
    dependency = _react_native_dependency(ctx)
    platform = _react_native_attr(ctx, "platform", "")
    if platform not in ["ios", "android"]:
        fail(ctx["label"]["id"] + ": platform must be `ios` or `android`")
    files = glob(ctx["srcs"])
    entry = _package_relative(ctx, _react_native_attr(ctx, "entry", "index.js"))
    if entry not in files:
        files.append(entry)
    metro_config_attr = _react_native_attr(ctx, "metro_config", "")
    metro_config_source = _package_relative(ctx, metro_config_attr) if metro_config_attr else ""
    if metro_config_source and metro_config_source not in files:
        files.append(metro_config_source)
    workspace, stage = _react_native_stage_project(ctx, dependency, _unique(files + [dependency["package_json"], dependency["lockfile"]]))
    staged_entry = _js_join(workspace, _js_relative(dependency["javascript_source_root"], entry))
    command_runner = ctx["scratch_dir"] + "/run-react-native-command.js"
    write_path(command_runner, _react_native_command_runner_source())
    bundle_name = _react_native_attr(ctx, "bundle_name", "main.jsbundle")
    bundle_dir = ctx["build_dir"] + "/bundle"
    assets = ctx["build_dir"] + "/assets"
    packager_bundle = bundle_dir + "/" + bundle_name + ".packager"
    packager_map = bundle_dir + "/" + bundle_name + ".packager.map"
    final_bundle = bundle_dir + "/" + bundle_name
    source_map = bundle_dir + "/" + bundle_name + ".map"
    metro_wrapper = ctx["scratch_dir"] + "/metro.bundle.config.js"
    write_path(metro_wrapper, _react_native_metro_config_source())
    dev = _react_native_attr(ctx, "dev", False)
    minify = _react_native_attr(ctx, "minify", not dev)
    hermes = _react_native_attr(ctx, "hermes", True)
    max_workers = _react_native_attr(ctx, "max_workers", 4)
    if max_workers < 1:
        fail(ctx["label"]["id"] + ": max_workers must be positive")
    for arg in _react_native_attr(ctx, "bundle_args", []):
        if arg == "--max-workers" or arg.startswith("--max-workers="):
            fail(ctx["label"]["id"] + ": set `max_workers` instead of passing --max-workers in bundle_args, so the bundle reserves memory for each worker")
    prepare_path(bundle_dir, kind = "remove", identifier = ctx["label"]["id"] + ":bundle-clean")
    prepare_path(bundle_dir, kind = "directory", identifier = ctx["label"]["id"] + ":bundle-prepare")
    argv = [
        tools["node"],
        execution_path(command_runner),
        "bundle",
        "--platform", platform,
        "--dev", "true" if dev else "false",
        "--minify", "true" if minify else "false",
        "--entry-file", execution_path(staged_entry),
        "--bundle-output", execution_path(packager_bundle if hermes else final_bundle),
        "--sourcemap-output", execution_path(packager_map if hermes else source_map),
        "--assets-dest", execution_path(assets),
        "--reset-cache",
        "--max-workers", str(max_workers),
        "--config", execution_path(metro_wrapper),
    ]
    metro_config = _js_join(workspace, _js_relative(dependency["javascript_source_root"], metro_config_source)) if metro_config_source else ""
    argv.extend(_react_native_attr(ctx, "bundle_args", []))
    metro_outputs = [assets]
    if hermes:
        metro_outputs.extend([packager_bundle, packager_map])
    else:
        metro_outputs.extend([final_bundle, source_map])
    run_action(
        display_name = "Bundle " + _basename(entry) + " with Metro · " + platform,
        # Metro otherwise sizes its worker pool from the core count, not from
        # memory, and each worker can hold several hundred megabytes.
        resources = {"cpu_slots": max_workers, "memory_bytes": (1024 + 768 * max_workers) * 1024 * 1024},
        presentation = _action_metadata(context = [_action_context("react-native.platform", platform)]),
        source_files = _action_source_files(files),
        argv = argv,
        inputs = _unique([workspace, dependency["node_modules"], metro_wrapper, command_runner]),
        outputs = metro_outputs,
        clean_paths = [assets],
        create_dirs = [assets, ctx["scratch_dir"] + "/home", _react_native_tmp_dir(ctx)],
        cwd = stage,
        env = dict({
            "HOME": execution_path(ctx["scratch_dir"] + "/home"),
            "NODE_PATH": execution_path(stage + "/node_modules"),
            "STRUO_REACT_NATIVE_PROJECT_ROOT": execution_path(stage),
            "STRUO_REACT_NATIVE_NODE_MODULES": execution_path(stage + "/node_modules"),
            "STRUO_REACT_NATIVE_WORKSPACE_NODE_MODULES": execution_path(workspace + "/node_modules"),
            "STRUO_REACT_NATIVE_METRO_CONFIG": execution_path(metro_config) if metro_config else "",
            "PATH": _react_native_path_env(tools),
        }, **_react_native_tmp_env(ctx)),
        toolchain_identity = tools["identity"] + "\x00metro\x00" + dependency["react_native_version"] + "\x00platform\x00" + platform,
        identifier = ctx["label"]["id"] + ":metro-bundle",
    )
    if hermes:
        hermes_runner = ctx["scratch_dir"] + "/run-hermes.js"
        write_path(hermes_runner, _react_native_hermes_runner_source())
        compiler_map = final_bundle + ".compiler.map"
        run_action(
            display_name = "Compile Hermes bytecode · " + bundle_name,
            source_files = _action_source_files([entry]),
            argv = [
                tools["node"],
                execution_path(hermes_runner),
                "-w",
                "-emit-binary",
                "-max-diagnostic-width=80",
                "-out", execution_path(final_bundle),
                execution_path(packager_bundle),
                "-O",
                "-output-source-map",
            ],
            inputs = [workspace, hermes_runner, packager_bundle, dependency["node_modules"]],
            outputs = [final_bundle, final_bundle + ".map"],
            cwd = stage,
            env = {
                "HOME": execution_path(ctx["scratch_dir"] + "/home"),
                "PATH": _react_native_path_env(tools),
            },
            create_dirs = [ctx["scratch_dir"] + "/home"],
            toolchain_identity = tools["identity"] + "\x00hermes-compiler\x00" + dependency["hermes_version"],
            identifier = ctx["label"]["id"] + ":hermes-compile",
        )
        copy_path(
            final_bundle + ".map",
            compiler_map,
            inputs = [final_bundle + ".map"],
            identifier = ctx["label"]["id"] + ":hermes-map",
            source_files = _action_source_files([final_bundle + ".map"]),
        )
        compose = ctx["scratch_dir"] + "/run-react-native-script.js"
        write_path(compose, _react_native_script_runner_source())
        run_action(
            display_name = "Compose JavaScript source maps · " + ctx["label"]["name"],
            source_files = _action_source_files([compose, packager_map, compiler_map, dependency["node_modules"]]),
            argv = [
                tools["node"],
                execution_path(compose),
                "react-native/scripts/compose-source-maps.js",
                execution_path(packager_map),
                execution_path(compiler_map),
                "-o", execution_path(source_map),
            ],
            inputs = [workspace, compose, packager_map, compiler_map, dependency["node_modules"]],
            outputs = [source_map],
            cwd = stage,
            toolchain_identity = tools["identity"] + "\x00hermes-source-map\x00" + dependency["hermes_version"],
            identifier = ctx["label"]["id"] + ":compose-source-maps",
        )
    return {
        "label_id": ctx["label"]["id"],
        "target_kind": "react_native_bundle",
        "platform": platform,
        "sources": files,
        "bundle": final_bundle,
        "source_map": source_map,
        "assets": assets,
        "react_native_bundle": True,
    }

def _react_native_codegen_impl(ctx):
    tools = _react_native_tools(ctx)
    dependency = _react_native_dependency(ctx)
    platform = _react_native_attr(ctx, "platform", "")
    if platform not in ["ios", "android", "all"]:
        fail(ctx["label"]["id"] + ": platform must be `ios`, `android`, or `all`")
    files = _unique(glob(ctx["srcs"]) + [dependency["package_json"], dependency["lockfile"]])
    workspace, stage = _react_native_stage_project(ctx, dependency, files)
    output = declare_output("generated")
    runner = ctx["scratch_dir"] + "/run-react-native-script.js"
    write_path(runner, _react_native_script_runner_source())
    prepare_path(output, kind = "remove", identifier = ctx["label"]["id"] + ":codegen-clean")
    run_action(
        display_name = "Generate React Native bindings · " + ctx["label"]["name"],
        source_files = _action_source_files(files),
        argv = [
            tools["node"],
            execution_path(runner),
            "react-native/scripts/generate-codegen-artifacts.js",
            "--path", execution_path(stage),
            "--targetPlatform", platform,
            "--outputPath", execution_path(output),
            "--source", "app",
            "--forceOutputPath",
        ],
        inputs = [workspace, runner, dependency["node_modules"]],
        outputs = [output],
        create_dirs = [output],
        cwd = stage,
        env = {
            "CI": "1",
            "PATH": _react_native_path_env(tools),
        },
        toolchain_identity = tools["identity"] + "\x00react-native-codegen\x00" + dependency["react_native_version"],
        identifier = ctx["label"]["id"] + ":codegen",
    )
    return {
        "label_id": ctx["label"]["id"],
        "target_kind": "react_native_codegen",
        "platform": platform,
        "generated_sources": output,
        "react_native_codegen": True,
    }

def _react_native_config_normalizer():
    return """const {spawnSync} = require("node:child_process");
const fs = require("node:fs");
const path = require("node:path");

const [specifier, projectRoot, output, reactNativeVersion, workspaceRoot = projectRoot] = process.argv.slice(2);
const cli = require.resolve(specifier, {paths: [projectRoot]});
const result = spawnSync(process.execPath, [cli, "config"], {
  cwd: projectRoot,
  encoding: "utf8",
  env: process.env,
});
if (result.status !== 0) {
  process.stderr.write(result.stderr || result.stdout);
  process.exit(result.status || 1);
}
const config = JSON.parse(result.stdout);
const realNodeModules = path.join(workspaceRoot, "node_modules");
const dependencyRoot = workspaceRoot;
const portablePath = (root, prefix, value) => {
  const relative = path.relative(root, value);
  if (relative === "") return prefix;
  if (relative !== ".." && !relative.startsWith(`..${path.sep}`) && !path.isAbsolute(relative)) {
    return [prefix, relative].filter(Boolean).join("/").split(path.sep).join("/");
  }
  return null;
};
const normalizePath = value => {
  if (!value || typeof value !== "string" || !path.isAbsolute(value)) return value;
  const canonical = fs.existsSync(value) ? fs.realpathSync(value) : value;
  const installed = portablePath(realNodeModules, "node_modules", canonical);
  if (installed) return installed;
  const dependency = portablePath(dependencyRoot, "", canonical);
  if (dependency) return dependency;
  const project = portablePath(projectRoot, "", canonical);
  if (project) return project;
  throw new Error(`React Native config returned a non-portable path: ${value}`);
};
const modules = Object.keys(config.dependencies || {}).sort().map(name => {
  const dependency = config.dependencies[name] || {};
  const ios = dependency.platforms?.ios || {};
  const android = dependency.platforms?.android || {};
  return {
    name,
    root: normalizePath(dependency.root),
    platforms: {
      ios: {
        podspec: normalizePath(ios.podspecPath),
      },
      android: {
        source_dir: normalizePath(android.sourceDir),
        library_name: android.libraryName || "",
        cmake_lists: normalizePath(android.cmakeListsPath),
        component_descriptors: android.componentDescriptors || [],
        pure_cxx: Boolean(android.isPureCxxDependency),
      },
    },
  };
});
fs.mkdirSync(path.dirname(output), {recursive: true});
fs.writeFileSync(output, JSON.stringify({
  schema: "struo.react_native.modules.v1",
  react_native_version: reactNativeVersion,
  modules,
}, null, 2) + "\\n");
"""

def _react_native_autolinking_impl(ctx):
    tools = _react_native_tools(ctx)
    dependency = _react_native_dependency(ctx)
    files = _unique(glob(ctx["srcs"]) + [dependency["package_json"], dependency["lockfile"]])
    workspace, stage = _react_native_stage_project(ctx, dependency, files)
    output = declare_output("react-native-modules.json")
    normalizer = ctx["scratch_dir"] + "/normalize-react-native-config.js"
    write_path(normalizer, _react_native_config_normalizer())
    run_action(
        display_name = "Discover React Native native modules · " + ctx["label"]["name"],
        source_files = _action_source_files(files),
        argv = [
            tools["node"],
            execution_path(normalizer),
            "react-native/cli.js",
            execution_path(stage),
            execution_path(output),
            dependency["react_native_version"],
            execution_path(workspace),
        ],
        inputs = [normalizer, workspace, dependency["node_modules"]],
        outputs = [output],
        cwd = stage,
        env = {
            "CI": "1",
            "PATH": _react_native_path_env(tools),
        },
        toolchain_identity = tools["identity"] + "\x00react-native-autolinking\x00" + dependency["react_native_version"],
        identifier = ctx["label"]["id"] + ":autolinking-snapshot",
    )
    return {
        "label_id": ctx["label"]["id"],
        "target_kind": "react_native_autolinking",
        "modules_snapshot": output,
        "react_native_autolinking": True,
    }

def _react_native_native_deps(ctx):
    dependency = None
    codegen = []
    autolinking = []
    bundles = []
    for dep in ctx["deps"]:
        if dep.get("react_native_dependency_set"):
            if dependency != None:
                fail(ctx["label"]["id"] + ": expected exactly one react_native_dependencies dependency")
            dependency = dep
        if dep.get("react_native_codegen"):
            codegen.append(dep)
        if dep.get("react_native_autolinking"):
            autolinking.append(dep)
        if dep.get("react_native_bundle"):
            bundles.append(dep)
    if dependency == None:
        fail(ctx["label"]["id"] + ": expected a react_native_dependencies dependency")
    return {
        "dependency": dependency,
        "codegen": codegen,
        "autolinking": autolinking,
        "bundles": bundles,
    }

def _react_native_bundle_sources(deps, platform):
    sources = []
    for bundle in deps["bundles"]:
        if bundle.get("platform") == platform:
            sources.extend(bundle.get("sources") or [])
    return _unique(sources)

def _react_native_apple_application_impl(ctx):
    deps = _react_native_native_deps(ctx)
    dependency = deps["dependency"]
    product_name = _react_native_attr(ctx, "product_name", ctx["label"]["name"])
    bundle_id = _react_native_attr(ctx, "bundle_id", "")
    workspace_name = _react_native_attr(ctx, "workspace", product_name + ".xcworkspace")
    scheme = _react_native_attr(ctx, "scheme", product_name)
    configuration = _react_native_attr(ctx, "configuration", "Debug")
    sdk = _react_native_attr(ctx, "sdk", "iphonesimulator")
    if sdk not in ["iphonesimulator", "iphoneos"]:
        fail(ctx["label"]["id"] + ": sdk must be `iphonesimulator` or `iphoneos`")
    native_root = _react_native_attr(ctx, "native_root", "ios")
    app = ctx["build_dir"] + "/" + product_name + ".app"
    if ctx["capability"] == "run":
        if sdk != "iphonesimulator":
            fail(ctx["label"]["id"] + ": run requires sdk `iphonesimulator`; device products must be installed through a signing and distribution workflow")
        xcrun = host_which("xcrun")
        destination = _react_native_attr(ctx, "simulator", "booted")
        run_action(
            display_name = "Install app on simulator · " + ctx["label"]["name"],
            source_files = _action_source_files([app]),
            argv = [xcrun, "simctl", "install", destination, execution_path(app)],
            inputs = [app],
            outputs = [],
            cacheable = False,
            toolchain_identity = "struo.react-native.apple.run.v1\x00" + xcrun,
            identifier = ctx["label"]["id"] + ":simulator-install",
        )
        run_action(
            display_name = "Launch app on simulator · " + ctx["label"]["name"],
            source_files = _action_source_files([app]),
            argv = [xcrun, "simctl", "launch", destination, bundle_id],
            inputs = [app],
            outputs = [],
            cacheable = False,
            toolchain_identity = "struo.react-native.apple.run.v1\x00" + xcrun,
            identifier = ctx["label"]["id"] + ":simulator-launch",
        )
        return {
            "label_id": ctx["label"]["id"],
            "target_kind": "react_native_apple_application",
            "app": app,
            "bundle_id": bundle_id,
        }
    bundle_sources = _react_native_bundle_sources(deps, "ios") if "debug" not in configuration.lower() else []
    files = _unique(_react_native_source_files(ctx, [
        native_root + "/Pods/**/*",
        native_root + "/build/**/*",
    ]) + bundle_sources + [dependency["package_json"], dependency["lockfile"]])
    workspace, stage = _react_native_stage_project(ctx, dependency, files)
    staged_native_root = _js_join(workspace, _js_relative(dependency["javascript_source_root"], _package_relative(ctx, native_root)))
    tools = _react_native_tools(ctx)
    bundle = _resolve_host_executable(_react_native_attr(ctx, "bundle", "bundle"))
    if not bundle:
        fail(ctx["label"]["id"] + ": Bundler executable was not found")
    xcodebuild = _resolve_host_executable(_react_native_attr(ctx, "xcodebuild", "xcodebuild"))
    if not xcodebuild:
        fail(ctx["label"]["id"] + ": xcodebuild was not found")
    bundle_version = host_command([bundle, "--version"]).strip()
    xcode_version = host_command([xcodebuild, "-version"]).strip()
    mise = host_which_optional("mise") or ""
    ruby_path_tools = [bundle] + ([mise] if mise else [])
    vendor_bundle = stage + "/vendor/bundle"
    gemfile = _js_join(workspace, _js_relative(dependency["javascript_source_root"], _package_relative(ctx, "Gemfile")))
    gemfile_lock = _js_join(workspace, _js_relative(dependency["javascript_source_root"], _package_relative(ctx, "Gemfile.lock")))
    action_home = ctx["scratch_dir"] + "/home"
    bundle_argv = [bundle, "install"]
    if not _react_native_attr(ctx, "allow_network", False):
        bundle_argv.append("--local")
    run_action(
        display_name = "Install Ruby dependencies · " + ctx["label"]["name"],
        source_files = _action_source_files([_package_relative(ctx, "Gemfile"), _package_relative(ctx, "Gemfile.lock")]),
        argv = bundle_argv,
        inputs = [gemfile, gemfile_lock],
        outputs = [vendor_bundle],
        clean_paths = [vendor_bundle],
        create_dirs = [action_home],
        cwd = stage,
        env = {
            "BUNDLE_GEMFILE": execution_path(gemfile),
            "BUNDLE_FROZEN": "true",
            "BUNDLE_PATH": execution_path(vendor_bundle),
            "BUNDLE_VERSION": "system",
            "HOME": execution_path(action_home),
            "LANG": "en_US.UTF-8",
            "LC_ALL": "en_US.UTF-8",
            "PATH": _react_native_path_env(tools, ruby_path_tools),
        },
        toolchain_identity = tools["identity"] + "\x00bundler\x00" + bundle_version + "\x00mise\x00" + mise,
        identifier = ctx["label"]["id"] + ":bundle-install",
    )
    pod_argv = [bundle, "exec", "pod", "install", "--deployment"]
    if not _react_native_attr(ctx, "allow_network", False):
        pod_argv.append("--no-repo-update")
    pod_outputs = [
        staged_native_root + "/Pods",
        staged_native_root + "/" + workspace_name,
        staged_native_root + "/build/generated",
    ]
    run_action(
        display_name = "Install CocoaPods dependencies · " + ctx["label"]["name"],
        source_files = _action_source_files([_package_relative(ctx, native_root + "/Podfile"), _package_relative(ctx, native_root + "/Podfile.lock")]),
        argv = pod_argv,
        inputs = [workspace, vendor_bundle, dependency["node_modules"]],
        outputs = pod_outputs,
        cwd = staged_native_root,
        env = {
            "BUNDLE_GEMFILE": execution_path(gemfile),
            "BUNDLE_FROZEN": "true",
            "BUNDLE_PATH": execution_path(vendor_bundle),
            "BUNDLE_VERSION": "system",
            "CI": "1",
            "HOME": execution_path(action_home),
            "LANG": "en_US.UTF-8",
            "LC_ALL": "en_US.UTF-8",
            "NODE_BINARY": tools["node"],
            "PATH": _react_native_path_env(tools, ruby_path_tools),
        },
        toolchain_identity = tools["identity"] + "\x00cocoapods\x00" + bundle_version + "\x00react-native\x00" + dependency["react_native_version"],
        identifier = ctx["label"]["id"] + ":pod-install",
    )
    derived_data = ctx["build_dir"] + "/DerivedData"
    built_app = derived_data + "/Build/Products/" + configuration + "-" + sdk + "/" + product_name + ".app"
    log = declare_output("xcodebuild.log")
    native_inputs = _unique([workspace, vendor_bundle] + [item["generated_sources"] for item in deps["codegen"]] + [item["modules_snapshot"] for item in deps["autolinking"]])
    xcode_argv = [
        xcodebuild,
        "-workspace", execution_path(staged_native_root + "/" + workspace_name),
        "-scheme", scheme,
        "-configuration", configuration,
        "-sdk", sdk,
        "-destination", "generic/platform=iOS Simulator" if sdk == "iphonesimulator" else "generic/platform=iOS",
        "-derivedDataPath", execution_path(derived_data),
    ]
    if sdk == "iphonesimulator":
        xcode_argv.append("CODE_SIGNING_ALLOWED=NO")
    xcode_argv.append("build")
    run_action(
        display_name = "Build React Native Apple app · " + ctx["label"]["name"],
        presentation = _action_metadata(context = [_action_context("apple.sdk", sdk), _action_context("apple.configuration", configuration)]),
        source_files = _action_source_files(files),
        argv = xcode_argv,
        inputs = native_inputs,
        outputs = [built_app, log],
        clean_paths = [derived_data],
        create_dirs = [_react_native_tmp_dir(ctx)],
        env = dict({
            "CI": "1",
            "HOME": execution_path(action_home),
            "LANG": "en_US.UTF-8",
            "LC_ALL": "en_US.UTF-8",
            "NODE_BINARY": tools["node"],
            "PATH": _react_native_path_env(tools, [bundle, xcodebuild]),
        }, **_react_native_tmp_env(ctx)),
        stdout = log,
        stderr = log,
        toolchain_identity = tools["identity"] + "\x00xcodebuild\x00" + xcode_version + "\x00react-native\x00" + dependency["react_native_version"] + "\x00hermes\x00" + dependency["hermes_version"],
        identifier = ctx["label"]["id"] + ":xcodebuild",
    )
    copy_path(
        built_app,
        app,
        kind = "tree",
        inputs = [built_app],
        identifier = ctx["label"]["id"] + ":application-product",
        source_files = _action_source_files([built_app]),
    )
    return {
        "label_id": ctx["label"]["id"],
        "target_kind": "react_native_apple_application",
        "app": app,
        "bundle_id": bundle_id,
        "logs": [log],
        "react_native_apple_application": True,
    }

def _react_native_android_application_impl(ctx):
    deps = _react_native_native_deps(ctx)
    dependency = deps["dependency"]
    application_id = _react_native_attr(ctx, "application_id", "")
    configuration = _react_native_attr(ctx, "configuration", "debug")
    native_root = _react_native_attr(ctx, "native_root", "android")
    module = _react_native_attr(ctx, "module", "app")
    task_suffix = configuration[0:1].upper() + configuration[1:]
    apk = ctx["build_dir"] + "/" + module + "-" + configuration + ".apk"
    if ctx["capability"] == "run":
        adb = _resolve_host_executable(_react_native_attr(ctx, "adb", "adb"))
        if not adb:
            fail(ctx["label"]["id"] + ": Android Debug Bridge executable was not found")
        adb_version = host_command([adb, "version"]).strip()
        adb_argv = [adb]
        adb_serial = _react_native_attr(ctx, "adb_serial", "")
        if adb_serial:
            adb_argv.extend(["-s", adb_serial])
        run_identity = "struo.react-native.android.run.v2\x00" + adb_version
        device_ready = declare_output("run/device-ready")
        installed = declare_output("run/installed")
        reversed_port = declare_output("run/metro-reversed")
        run_action(
            display_name = "Wait for Android device · " + ctx["label"]["name"],
            argv = adb_argv + ["wait-for-device"],
            outputs = [],
            cacheable = False,
            toolchain_identity = run_identity,
            identifier = ctx["label"]["id"] + ":android-wait",
        )
        run_action(
            display_name = "Wait for Android boot · " + ctx["label"]["name"],
            argv = adb_argv + ["shell", _android_device_ready_script()],
            outputs = [],
            cacheable = False,
            toolchain_identity = run_identity,
            identifier = ctx["label"]["id"] + ":android-ready",
        )
        write_path(device_ready, "")
        run_action(
            display_name = "Install Android app · " + ctx["label"]["name"],
            source_files = _action_source_files([apk, device_ready]),
            argv = adb_argv + ["install", "-r", "-d", execution_path(apk)],
            inputs = [apk, device_ready],
            outputs = [],
            cacheable = False,
            toolchain_identity = run_identity,
            identifier = ctx["label"]["id"] + ":android-install",
        )
        write_path(installed, "")
        metro_port = str(_react_native_attr(ctx, "metro_port", 8081))
        run_action(
            display_name = "Connect device to Metro · " + ctx["label"]["name"],
            source_files = _action_source_files([installed]),
            argv = adb_argv + ["reverse", "tcp:" + metro_port, "tcp:" + metro_port],
            inputs = [installed],
            outputs = [],
            cacheable = False,
            toolchain_identity = run_identity,
            identifier = ctx["label"]["id"] + ":android-metro-reverse",
        )
        write_path(reversed_port, "")
        activity = _react_native_attr(ctx, "launch_activity", "")
        component = _android_launch_component(application_id, activity)
        launch = adb_argv + ["shell", "am", "start", "-n", component] if component else adb_argv + ["shell", _android_launcher_script(application_id)]
        run_action(
            display_name = "Launch Android app · " + ctx["label"]["name"],
            source_files = _action_source_files([reversed_port]),
            argv = launch,
            inputs = [reversed_port],
            outputs = [],
            cacheable = False,
            toolchain_identity = run_identity,
            identifier = ctx["label"]["id"] + ":android-launch",
        )
        return {
            "label_id": ctx["label"]["id"],
            "target_kind": "react_native_android_application",
            "apk": apk,
            "application_id": application_id,
        }
    bundle_sources = _react_native_bundle_sources(deps, "android") if "debug" not in configuration.lower() else []
    files = _unique(_react_native_source_files(ctx, [
        native_root + "/.gradle/**/*",
        native_root + "/build/**/*",
        native_root + "/**/build/**/*",
    ]) + bundle_sources + [dependency["package_json"], dependency["lockfile"]])
    workspace, stage = _react_native_stage_project(ctx, dependency, files)
    staged_native_root = _js_join(workspace, _js_relative(dependency["javascript_source_root"], _package_relative(ctx, native_root)))
    apk_path_attr = _react_native_attr(ctx, "apk_path", "")
    built_apk = _js_join(workspace, _js_relative(dependency["javascript_source_root"], _package_relative(ctx, apk_path_attr))) if apk_path_attr else staged_native_root + "/" + module + "/build/outputs/apk/" + configuration + "/" + module + "-" + configuration + ".apk"
    tools = _react_native_tools(ctx)
    java = _resolve_host_executable(_react_native_attr(ctx, "java", "java"))
    if not java:
        fail(ctx["label"]["id"] + ": Java executable was not found")
    java_version = host_command([java, "-version"], merge_stderr = True).strip()
    wrapper_jar = staged_native_root + "/gradle/wrapper/gradle-wrapper.jar"
    android_home = _react_native_attr(ctx, "android_sdk", "") or host_env("ANDROID_HOME")
    if not android_home:
        fail(ctx["label"]["id"] + ": Android Software Development Kit root was not found; set android_sdk or ANDROID_HOME")
    android_ndk = _react_native_attr(ctx, "android_ndk", "") or host_env("ANDROID_NDK_HOME")
    gradle_user_home = host_env("GRADLE_USER_HOME") or (host_env("HOME") + "/.gradle")
    log = declare_output("gradle.log")
    argv = [
        java,
        "-classpath", execution_path(wrapper_jar),
        "org.gradle.wrapper.GradleWrapperMain",
        module + ":assemble" + task_suffix,
        "--stacktrace",
    ]
    architectures = _react_native_attr(ctx, "architectures", [])
    if architectures:
        argv.append("-PreactNativeArchitectures=" + ",".join(architectures))
    if not _react_native_attr(ctx, "allow_network", False):
        argv.append("--offline")
    argv.extend(_react_native_attr(ctx, "gradle_args", []))
    native_inputs = _unique([workspace, dependency["node_modules"]] + [item["generated_sources"] for item in deps["codegen"]] + [item["modules_snapshot"] for item in deps["autolinking"]])
    run_action(
        display_name = "Build React Native Android app · " + ctx["label"]["name"],
        presentation = _action_metadata(context = [_action_context("android.configuration", configuration)]),
        source_files = _action_source_files(files),
        argv = argv,
        inputs = native_inputs,
        outputs = [built_apk, log],
        create_dirs = [_react_native_tmp_dir(ctx)],
        cwd = staged_native_root,
        env = dict({
            "ANDROID_HOME": android_home,
            "ANDROID_NDK_HOME": android_ndk,
            "CI": "1",
            "GRADLE_USER_HOME": gradle_user_home,
            "HOME": host_env("HOME"),
            "NODE_BINARY": tools["node"],
            "PATH": _react_native_path_env(tools, [java]),
        }, **_react_native_tmp_env(ctx)),
        stdout = log,
        stderr = log,
        toolchain_identity = tools["identity"] + "\x00java\x00" + java_version + "\x00android-sdk\x00" + android_home + "\x00android-ndk\x00" + android_ndk + "\x00react-native\x00" + dependency["react_native_version"] + "\x00hermes\x00" + dependency["hermes_version"],
        identifier = ctx["label"]["id"] + ":gradle",
    )
    copy_path(
        built_apk,
        apk,
        inputs = [built_apk],
        identifier = ctx["label"]["id"] + ":application-package",
        source_files = _action_source_files([built_apk]),
    )
    return {
        "label_id": ctx["label"]["id"],
        "target_kind": "react_native_android_application",
        "apk": apk,
        "application_id": application_id,
        "logs": [log],
        "react_native_android_application": True,
    }

def _react_native_tmp_dir(ctx):
    return ctx["scratch_dir"] + "/tmp"

# Metro keeps its cache under `os.tmpdir()`, and React Native's bundle command,
# Xcode script phase, and Gradle task all pass `--reset-cache`, so a shared host
# temporary directory lets concurrent bundles wipe each other's cache. Node reads
# `TMPDIR` on Unix and `TEMP` or `TMP` on Windows.
def _react_native_tmp_env(ctx):
    path = execution_path(_react_native_tmp_dir(ctx))
    return {"TMPDIR": path, "TEMP": path, "TMP": path}

def _react_native_metro_config_source():
    return """const path = require("node:path");
const fs = require("node:fs");
const {createRequire} = require("node:module");
const projectRoot = path.resolve(process.cwd(), process.env.STRUO_REACT_NATIVE_PROJECT_ROOT);
const selectedNodeModules = path.resolve(process.cwd(), process.env.STRUO_REACT_NATIVE_NODE_MODULES);
const nodeModules = fs.realpathSync(fs.existsSync(selectedNodeModules) ? selectedNodeModules : process.env.STRUO_REACT_NATIVE_WORKSPACE_NODE_MODULES);
const dependencyRoot = path.dirname(fs.realpathSync(process.env.STRUO_REACT_NATIVE_WORKSPACE_NODE_MODULES));
const requireFromDependencies = createRequire(path.join(nodeModules, "package.json"));
const {getDefaultConfig, mergeConfig} = requireFromDependencies("@react-native/metro-config");
const userConfigPath = process.env.STRUO_REACT_NATIVE_METRO_CONFIG;
const userConfig = userConfigPath ? require(path.resolve(projectRoot, userConfigPath)) : {};
module.exports = mergeConfig(getDefaultConfig(projectRoot), userConfig, {
  projectRoot,
  watchFolders: [...new Set([projectRoot, dependencyRoot, ...(userConfig.watchFolders || [])])],
  resolver: {
    ...(userConfig.resolver || {}),
    nodeModulesPaths: [nodeModules, ...((userConfig.resolver || {}).nodeModulesPaths || [])],
  },
});
"""

def _react_native_metro_impl(ctx):
    tools = _react_native_tools(ctx)
    dependency = _react_native_dependency(ctx)
    if ctx["capability"] != "run":
        return {
            "label_id": ctx["label"]["id"],
            "target_kind": "react_native_metro",
            "project_root": _react_native_package_root(ctx),
            "react_native_metro": True,
        }
    config = ctx["scratch_dir"] + "/metro.struo.config.js"
    write_path(config, _react_native_metro_config_source())
    workspace = ctx["build_dir"] + "/project"
    member = dependency.get("javascript_member") or ""
    stage = _js_join(workspace, member)
    metro_config_attr = _react_native_attr(ctx, "metro_config", "")
    metro_config = _package_relative(ctx, metro_config_attr) if metro_config_attr else ""
    prepare_path(workspace, kind = "remove", identifier = ctx["label"]["id"] + ":project-clean")
    prepare_path(workspace, kind = "directory", identifier = ctx["label"]["id"] + ":project-prepare")
    dependency_stage = ctx["build_dir"] + "/dependencies"
    stable_node_modules = _js_join(workspace, member, "node_modules")
    # Keep the live server on an immutable dependency snapshot if another
    # target refreshes the shared dependency output while Metro is running.
    copy_path(
        dependency["javascript_root"],
        dependency_stage,
        kind = "tree",
        inputs = [dependency["javascript_root"]],
        identifier = ctx["label"]["id"] + ":snapshot-dependencies",
        source_files = _action_source_files([dependency["javascript_root"]]),
    )
    for source in dependency.get("javascript_sources") or []:
        relative = _js_relative(dependency["javascript_source_root"], source)
        copy_path(source, _js_join(dependency_stage, relative), inputs = [source], identifier = ctx["label"]["id"] + ":snapshot:" + relative, source_files = _action_source_files([source]))
    copy_path(
        dependency_stage,
        workspace,
        kind = "tree",
        inputs = [dependency_stage],
        identifier = ctx["label"]["id"] + ":stage-dependencies",
    )
    for source in [dependency["package_json"], dependency["lockfile"]]:
        relative = _js_relative(dependency["javascript_source_root"], source)
        copy_path(source, _js_join(workspace, relative), inputs = [source], identifier = ctx["label"]["id"] + ":stage:" + relative, source_files = _action_source_files([source]))
    command_runner = ctx["scratch_dir"] + "/run-react-native-command.js"
    write_path(command_runner, _react_native_command_runner_source())
    project_root = _js_join(dependency["javascript_source_root"], member) or "."
    argv = [
        tools["node"],
        execution_path(command_runner),
        "start",
        "--config", execution_path(config),
        "--projectRoot", execution_path(project_root),
        "--port", str(_react_native_attr(ctx, "port", 8081)),
        "--host", _react_native_attr(ctx, "host", "127.0.0.1"),
        "--no-interactive",
    ]
    if _react_native_attr(ctx, "reset_cache", False):
        argv.append("--reset-cache")
    run_action(
        display_name = "Start Metro development server · " + ctx["label"]["name"],
        source_files = _action_source_files(_unique(glob(ctx["srcs"]) + [config, stage] + ([metro_config] if metro_config else []))),
        argv = argv,
        inputs = _unique(glob(ctx["srcs"]) + [config, command_runner, workspace, dependency_stage] + ([metro_config] if metro_config else [])),
        outputs = [],
        create_dirs = [ctx["scratch_dir"] + "/home"],
        cwd = stage,
        env = {
            "HOME": execution_path(ctx["scratch_dir"] + "/home"),
            "NODE_PATH": execution_path(stable_node_modules),
            "STRUO_REACT_NATIVE_PROJECT_ROOT": execution_path(project_root),
            "STRUO_REACT_NATIVE_NODE_MODULES": execution_path(stable_node_modules),
            "STRUO_REACT_NATIVE_WORKSPACE_NODE_MODULES": execution_path(workspace + "/node_modules"),
            "STRUO_REACT_NATIVE_METRO_CONFIG": execution_path(metro_config) if metro_config else "",
            "PATH": _react_native_path_env(tools),
        },
        cacheable = False,
        toolchain_identity = tools["identity"] + "\x00metro-server\x00" + dependency["react_native_version"],
        identifier = ctx["label"]["id"] + ":metro",
    )
    return {
        "label_id": ctx["label"]["id"],
        "target_kind": "react_native_metro",
        "project_root": project_root,
        "react_native_metro": True,
    }

_REACT_NATIVE_EXAMPLE = [
    example(
        "react-native-application-minimal",
        name = "React Native New Architecture application",
        use_when = "You want a current React Native application with Hermes, Fabric, iOS, Android, and Metro development mode.",
        platforms = ["macos"],
    ),
]

_REACT_NATIVE_DEPENDENCY_REFERENCES = [
    source_reference(
        "React Native Community command-line tool",
        "autolinking",
        "https://github.com/react-native-community/cli/blob/main/docs/autolinking.md",
        "Import React Native module discovery and platform metadata.",
    ),
    source_reference(
        "React Native",
        "Codegen",
        "https://reactnative.dev/docs/the-new-architecture/what-is-codegen",
        "Generate New Architecture native interfaces from JavaScript and TypeScript specifications.",
    ),
    source_reference(
        "npm",
        "Clean installs",
        "https://docs.npmjs.com/cli/commands/npm-ci",
        "Install npm dependencies without changing the lockfile.",
    ),
    source_reference(
        "pnpm",
        "Frozen installs",
        "https://pnpm.io/cli/install#--frozen-lockfile",
        "Install pnpm dependencies without changing the lockfile.",
    ),
    source_reference(
        "Yarn",
        "Immutable installs",
        "https://yarnpkg.com/cli/install",
        "Install Yarn dependencies without changing the lockfile.",
    ),
    source_reference(
        "Bun",
        "Frozen installs",
        "https://bun.sh/docs/pm/cli/install",
        "Install Bun dependencies without changing the lockfile.",
    ),
]

_JAVASCRIPT_DEPENDENCY_ATTRS = [
    attr("member", "string", default = "\"\"", docs = "Workspace member whose package closure this provider exposes. Empty selects the root; unrelated members are not build prerequisites.", configurable = False),
    attr("package_json", "string", default = "\"package.json\"", docs = "Package-relative JavaScript package manifest. In a workspace, use the root manifest.", configurable = False),
    attr("package_manager", "string", default = "\"auto\"", docs = "`auto`, `npm`, `pnpm`, `yarn`, or `bun`. Auto uses packageManager, the lockfile name, or the only declared supported lockfile.", configurable = False),
    attr("package_manager_executable", "string", docs = "Unsupported native installer override; graph-owned dependencies do not run an installer.", configurable = False),
    attr("lockfile", "string", default = "\"\"", docs = "Package-relative lockfile. Auto-detected when omitted.", configurable = False),
    attr("npmrc", "string", docs = "Unsupported native installer override; configure supported registry mappings in the root .npmrc.", configurable = False),
    attr("package_manager_files", "list<string>", docs = "Unsupported native installer override; graph-owned dependencies read supported root configuration directly.", configurable = False),
    attr("resolver_inputs", "list<string>", default = "[]", docs = "Manifest, lockfile, package manager configuration, and any module snapshot text supplied to the resolver.", configurable = False),
    attr("node", "string", docs = "Unsupported native installer override; graph materialization resolves Node.js through its toolchain.", configurable = False),
    attr("allow_network", "bool", docs = "Unsupported native installer override; graph fetches use Struo execution and cache infrastructure.", configurable = False),
    attr("install_args", "list<string>", docs = "Unsupported native installer override; graph-owned dependencies do not run an installer.", configurable = False),
    attr("_package_manager", "string", default = "\"npm\"", docs = "Resolver-owned package manager.", configurable = False),
]

_JAVASCRIPT_DEPENDENCY_TOOLS = [
    _REACT_NATIVE_NODE_TOOL,
]

_REACT_NATIVE_WORKSPACE_EXCLUDES = _native_project_generated_dirs() + ["node_modules", "dist", "lib", "Pods", "build", ".expo", ".git", ".struo"]
_REACT_NATIVE_WORKSPACE_PRUNING = ["**/" + directory + "/**" for directory in _REACT_NATIVE_WORKSPACE_EXCLUDES]

def _react_native_workspace_resolver(ctx):
    files = ctx["files"]
    manifest = json_decode(files["package.json"])
    bob = manifest.get("react-native-builder-bob") or {}
    scripts = manifest.get("scripts") or {}
    build_script = "prepack" if (scripts.get("prepack") or "").strip() == "bob build" else "build"
    if type(bob) != "dict" or not bob or (scripts.get(build_script) or "").strip() != "bob build":
        return []
    source = bob.get("source") or "src"
    output = bob.get("output") or "lib"
    source_files = [source + "/**/*"]
    root_config = [".babelrc*", "babel.config.*", "babel.js", "tsconfig*.json", "metro.config.*", "react-native.config.*"]
    targets = []
    roots = []
    tests = []
    if (scripts.get("test") or "").strip() == "jest" and type(manifest.get("jest")) == "dict" and not any([key in manifest["jest"] for key in ["projects", "rootDir", "roots", "testMatch", "testRegex"]]):
        jest = manifest["jest"]
        test_sources = ["tests/**/*", "**/__tests__/**/*", "**/__snapshots__/**/*.snap"] + ["**/" + suffix + "." + ext for suffix in ["*.test", "*.spec", "test", "spec"] for ext in ["js", "jsx", "ts", "tsx", "mjs", "cjs", "mts", "cts"]]
        excludes = ["**/node_modules/**", "**/.git/**", "**/.struo/**", output.rstrip("/") + "/**", "coverage/**"]
        for key in ["setupFiles", "setupFilesAfterEnv", "snapshotSerializers"]:
            test_sources.extend([path[len("<rootDir>/"):] for path in (jest.get(key) or []) if path.startswith("<rootDir>/")])
        config = ["package.json"] + root_config + list(_REACT_NATIVE_LOCKFILES.values())
        targets.append({"name": "jest", "kind": "jest_test", "srcs": source_files, "attrs": {"unit": "suite", "_native_discovery": True, "config": config, "data": test_sources, "srcs_exclude": excludes, "_affected_srcs": source_files + test_sources + config}})
        tests.append("jest")

    lockfiles = [path for path in _REACT_NATIVE_LOCKFILES.values() if path in files]
    if lockfiles:
        package_manager = _react_native_package_manager(ctx, {}, manifest)
        manager = package_manager["manager"]
        lockfile = package_manager["lockfile"]
        if lockfile not in files:
            return {"targets": targets, "roots": roots, "attrs": {"_default_test_roots": tests, "_affected_srcs": ["**/*"]}} if tests else []
        config = []
        yarn_config = {}
        if manager == "yarn" and ".yarnrc.yml" in files:
            config.append(".yarnrc.yml")
            yarn_config = _javascript_validate_configuration(ctx, ".yarnrc.yml", files[".yarnrc.yml"])
        package = ctx["label"]["package"]
        prefix = package + "/" if package else ""
        root = workspace_root() + "/" + prefix
        workspaces = manifest.get("workspaces") or []
        workspaces = (workspaces.get("packages") or []) if type(workspaces) == "dict" else workspaces
        if manager == "pnpm" and "pnpm-workspace.yaml" in files:
            config.append("pnpm-workspace.yaml")
            workspaces = (yaml_decode(files["pnpm-workspace.yaml"]) or {}).get("packages") or []
        if any([any([character in pattern for character in ["{", "}", "(", ")"]]) for pattern in workspaces]):
            return {"targets": targets, "roots": roots, "attrs": {"_default_test_roots": tests, "_affected_srcs": ["**/*"]}} if tests else []
        excluded_patterns = [path[1:].removeprefix("./").rstrip("/") + "/package.json" for path in workspaces if path.startswith("!") and len(path) > 1]
        excluded = {path[len(prefix):]: True for path in glob(excluded_patterns, exclude = _REACT_NATIVE_WORKSPACE_PRUNING) if path.startswith(prefix)}
        patterns = [path.removeprefix("./").rstrip("/") + "/package.json" for path in workspaces if path and not path.startswith("/") and not path.startswith("!") and ".." not in path.split("/") and "\\" not in path]
        manifests = []
        for pattern in patterns:
            if any([wildcard in pattern for wildcard in ["*", "?", "["]]):
                manifests.extend([path[len(prefix):] for path in glob([pattern], exclude = _REACT_NATIVE_WORKSPACE_PRUNING) if path.startswith(prefix)])
            elif host_file_exists(root + pattern):
                manifests.append(pattern)
        manifests = sorted(_unique([path for path in manifests if path != "package.json" and path not in excluded and host_path_is_within(root + path, root)]))
        prepare = scripts.get("prepare") or ""
        if not workspaces and build_script == "build" and prepare.strip() == "bob build" and not any([scripts.get(hook) for hook in ["prebuild", "postbuild", "preprepare", "postprepare"]]):
            dependency_graph, _ = _js_resolve_dependencies(dict(ctx, attrs = {"lockfile": lockfile}), modeled_root_prepare = prepare)
            targets.extend(dependency_graph["targets"])
        else:
            targets.append({"name": "react-native-dependencies", "kind": "javascript_dependencies", "srcs": manifests, "attrs": {
                "lockfile": lockfile,
                "resolver_inputs": ["package.json", lockfile] + config,
            }})
        targets.append({"name": "library", "kind": "javascript_build", "deps": ["./node_modules"], "srcs": source_files, "attrs": {"script": build_script, "outputs": [output], "export_products": True, "data": root_config + ["scripts/**/*"], "srcs_exclude": ["**/node_modules/**", "**/.git/**", "**/.struo/**"], "ignore_source_symlinks": True}})
        roots.append("library")
        for path in manifests:
            directory = _parent_dir(path)
            app_root = root + directory + "/"
            if not host_file_exists(app_root + "app.json") or any([host_file_exists(app_root + name) for name in ["app.config.js", "app.config.ts"]]):
                continue
            app = json_decode(host_file_read(root + path))
            if not (app.get("dependencies") or {}).get("expo"):
                continue
            app_files = [directory + "/**/*"]
            app_excludes = [directory + "/" + generated + "/**" for generated in ["android", "ios", "dist", ".expo", "coverage"]]
            app_excludes.extend(["**/" + generated + "/**" for generated in ["node_modules", ".git", ".struo"]])
            app_excludes.extend([directory + "/**/" + config for config in [".env*", ".npmrc", ".yarnrc", ".yarnrc.yml", ".netrc"]])
            app_deps = ["./" + _js_member_target(directory)]
            if manifest.get("name") in (app.get("dependencies") or {}) or manifest.get("name") in (app.get("devDependencies") or {}):
                app_deps.append("./library")
            name = "expo-" + _react_native_safe_name(directory)
            targets.append({"name": name, "kind": "javascript_build", "deps": app_deps, "srcs": source_files + app_files, "attrs": {
                "command": "expo", "args": ["export", "--platform", "all", "--no-bytecode"], "package_dir": directory, "outputs": [directory + "/dist"], "data": root_config, "srcs_exclude": app_excludes, "ignore_source_symlinks": True,
            }})
            roots.append(name)
    return {"targets": targets, "roots": roots, "attrs": {"_default_test_roots": tests, "_affected_srcs": ["**/*"]} if tests else {}}

def _react_native_workspace_impl(ctx):
    return {"label_id": ctx["label"]["id"], "target_kind": "react_native_workspace", "targets": ctx["deps"]}

react_native_workspace = target_kind(
    docs = "Discovers Bob library builds, embedded Jest suites, and Expo exports declared by a React Native library workspace.",
    attrs = [
        attr("resolver_inputs", "list<string>", default = "[]", docs = "Native package manifests, lockfiles, and application configuration read during discovery.", configurable = False),
        attr("_default_test_roots", "list<string>", default = "[]", docs = "First-party test targets reported by the resolver.", configurable = False),
        attr("_affected_srcs", "list<string>", default = "[]", docs = "Claims workspace paths no generated target reads so they do not fall back to this workspace's tests.", configurable = False),
    ],
    deps = [dep("deps", ["javascript_build"], "Native workspace build entry points.")],
    capabilities = [capability("build", [])],
    examples = [example("react-native-library-minimal", name = "React Native library", use_when = "Build a Bob library from its native package.json without authoring Struo targets.")],
    source_references = [
        source_reference("Bob", "Build configuration", "https://callstack.github.io/react-native-builder-bob/build", "Read package.json source, output, and build script settings."),
        source_reference("Expo", "Export", "https://docs.expo.dev/more/expo-cli/#export", "Export an Expo application's JavaScript and assets."),
        source_reference("Jest", "Configuration", "https://jestjs.io/docs/configuration", "Run a suite configured in package.json."),
    ],
    resolver = _react_native_workspace_resolver,
    impl = _react_native_workspace_impl,
)

react_native_library = native_project(
    target_kind = "react_native_workspace",
    target_name = "react-native",
    markers = ["package.json"],
    primary_json_pointer = "/react-native-builder-bob",
    inputs = list(_REACT_NATIVE_LOCKFILES.values()) + [".yarnrc.yml", "pnpm-workspace.yaml"],
    manifests = list(_REACT_NATIVE_LOCKFILES.values()) + ["pnpm-workspace.yaml", "**/package.json", "**/app.json"],
    exclude = _REACT_NATIVE_WORKSPACE_EXCLUDES,
    input_exclude = _REACT_NATIVE_WORKSPACE_EXCLUDES,
    claimed_by = ["react_native_dependencies"],
)

react_native_dependencies = target_kind(
    docs = "Materializes supported locked registry/workspace packages as graph-owned package and layout actions, exposing React Native and Hermes identities without a native package-manager install. Approved dependency hooks run uncached; workspace hooks, local directory/Git sources and native installation overrides reject explicitly.",
    attrs = _JAVASCRIPT_DEPENDENCY_ATTRS + [
        attr("modules_snapshot", "string", docs = "Optional checked-in normalized react-native config snapshot.", configurable = False),
        attr("_react_native_resolved", "bool", default = "false", docs = "Resolver-owned locked-graph marker.", configurable = False),
        attr("_lockfile", "string", default = "\"package-lock.json\"", docs = "Resolver-owned lockfile path.", configurable = False),
        attr("_react_native_version", "string", default = "\"\"", docs = "Resolver-owned React Native version.", configurable = False),
        attr("_hermes_version", "string", default = "\"\"", docs = "Resolver-owned Hermes compiler and runtime version.", configurable = False),
        attr("_react_native_module_targets", "list<string>", default = "[]", docs = "Resolver-owned synthetic module target names.", configurable = False),
    ],
    deps = [dep("deps", ["react_native_module", "javascript_dependency_set"], "Locked native modules and the graph-owned root package layout emitted by the resolver.")],
    providers = ["javascript_dependency_set", "react_native_dependency_set"],
    capabilities = [capability("build", ["node_modules"])],
    tools = _JAVASCRIPT_DEPENDENCY_TOOLS,
    examples = _REACT_NATIVE_EXAMPLE,
    source_references = _REACT_NATIVE_DEPENDENCY_REFERENCES,
    resolver = _react_native_dependencies_resolver,
    impl = _react_native_dependencies_impl,
)

react_native_module = target_kind(
    docs = "One locked React Native native module generated from the checked-in autolinking snapshot.",
    attrs = [
        attr("module_name", "string", required = True, docs = "JavaScript package name.", configurable = False),
        attr("version", "string", required = True, docs = "Locked package version.", configurable = False),
        attr("source_root", "string", required = True, docs = "Installed package source root.", configurable = False),
        attr("ios_podspec", "string", docs = "iOS podspec path reported by autolinking.", configurable = False),
        attr("android_source_dir", "string", docs = "Android project directory reported by autolinking.", configurable = False),
        attr("android_library_name", "string", docs = "New Architecture Android library name.", configurable = False),
        attr("android_cmake_lists", "string", docs = "CMake project path reported by autolinking.", configurable = False),
        attr("android_component_descriptors", "list<string>", default = "[]", docs = "Fabric component descriptor names.", configurable = False),
        attr("pure_cxx", "bool", default = "false", docs = "Whether the module is implemented entirely in C++.", configurable = False),
        attr("_react_native_locked", "bool", default = "false", docs = "Resolver-owned locked-module marker.", configurable = False),
    ],
    providers = ["react_native_module"],
    capabilities = [capability("build", [])],
    examples = _REACT_NATIVE_EXAMPLE,
    source_references = _REACT_NATIVE_DEPENDENCY_REFERENCES,
    impl = _react_native_module_impl,
)

react_native_bundle = target_kind(
    docs = "Bundles JavaScript and platform assets with Metro, then compiles the release bundle with the Hermes compiler paired to React Native.",
    attrs = [
        attr("platform", "string", required = True, docs = "`ios` or `android`.", configurable = False, allowed_values = ["ios", "android"]),
        attr("entry", "string", default = "\"index.js\"", docs = "Package-relative JavaScript entry file.", configurable = False),
        attr("bundle_name", "string", default = "\"main.jsbundle\"", docs = "Final bundle filename.", configurable = False),
        attr("metro_config", "string", docs = "Package-relative Metro configuration.", configurable = False),
        attr("dev", "bool", default = "false", docs = "Generate a development bundle.", configurable = True),
        attr("minify", "bool", default = "true", docs = "Minify the Metro bundle.", configurable = True),
        attr("hermes", "bool", default = "true", docs = "Compile the Metro output to Hermes bytecode.", configurable = False),
        attr("bundle_args", "list<string>", default = "[]", docs = "Additional Metro bundle arguments.", configurable = True),
        attr("max_workers", "int", default = "4", docs = "Metro transform workers. The bundle reserves CPU and memory for each.", configurable = False),
        attr("node", "string", default = "\"node\"", docs = "Node.js executable.", configurable = False),
    ],
    deps = [dep("deps", ["react_native_dependency_set"], "Locked JavaScript dependencies used by Metro and Hermes.")],
    providers = ["react_native_bundle"],
    capabilities = [capability("build", ["default", "bundle", "source_map", "assets"])],
    tools = [_REACT_NATIVE_NODE_TOOL],
    examples = _REACT_NATIVE_EXAMPLE,
    impl = _react_native_bundle_impl,
)

react_native_codegen = target_kind(
    docs = "Runs the React Native New Architecture code generator for application and native-module specifications.",
    attrs = [
        attr("platform", "string", required = True, docs = "`ios`, `android`, or `all`.", configurable = False, allowed_values = ["ios", "android", "all"]),
        attr("node", "string", default = "\"node\"", docs = "Node.js executable.", configurable = False),
    ],
    deps = [dep("deps", ["react_native_dependency_set"], "Locked React Native packages containing the code generator.")],
    providers = ["react_native_codegen"],
    capabilities = [capability("build", ["default", "generated_sources"])],
    tools = [_REACT_NATIVE_NODE_TOOL],
    examples = _REACT_NATIVE_EXAMPLE,
    source_references = _REACT_NATIVE_DEPENDENCY_REFERENCES,
    impl = _react_native_codegen_impl,
)

react_native_autolinking = target_kind(
    docs = "Executes React Native module discovery as an explicit action and emits a normalized app-scoped module snapshot.",
    attrs = [
        attr("node", "string", default = "\"node\"", docs = "Node.js executable.", configurable = False),
    ],
    deps = [dep("deps", ["react_native_dependency_set"], "Locked packages inspected for native modules.")],
    providers = ["react_native_autolinking"],
    capabilities = [capability("build", ["default", "modules_snapshot"])],
    tools = [_REACT_NATIVE_NODE_TOOL],
    examples = _REACT_NATIVE_EXAMPLE,
    source_references = _REACT_NATIVE_DEPENDENCY_REFERENCES,
    impl = _react_native_autolinking_impl,
)

react_native_apple_application = target_kind(
    docs = "Builds and runs a current React Native iOS native project with CocoaPods, New Architecture code generation, and Hermes.",
    resolver = lambda ctx: _dependency_inventory_partial(ctx, "react-native-native.v1"),
    resolver_metadata_only = True,
    attrs = _DEPENDENCY_INVENTORY_ATTRS + [
        attr("bundle_id", "string", required = True, docs = "Application bundle identifier.", configurable = False),
        attr("product_name", "string", docs = "Apple product name. Defaults to the target name.", configurable = False),
        attr("native_root", "string", default = "\"ios\"", docs = "Package-relative iOS project directory.", configurable = False),
        attr("workspace", "string", docs = "Workspace filename. Defaults to product_name.xcworkspace.", configurable = False),
        attr("scheme", "string", docs = "Xcode scheme. Defaults to product_name.", configurable = False),
        attr("configuration", "string", default = "\"Debug\"", docs = "Xcode build configuration.", configurable = True),
        attr("sdk", "string", default = "\"iphonesimulator\"", docs = "Apple software development kit identifier.", configurable = False, allowed_values = ["iphonesimulator", "iphoneos"]),
        attr("simulator", "string", default = "\"booted\"", docs = "Simulator identifier used by the run capability.", configurable = False),
        attr("exclude_srcs", "list<string>", default = "[]", docs = "Additional source patterns excluded while staging the native project.", configurable = False),
        attr("node", "string", default = "\"node\"", docs = "Node.js executable.", configurable = False),
        attr("bundle", "string", default = "\"bundle\"", docs = "Ruby Bundler executable.", configurable = False),
        attr("xcodebuild", "string", default = "\"xcodebuild\"", docs = "Xcode build executable.", configurable = False),
        attr("allow_network", "bool", default = "false", docs = "Allow Bundler and CocoaPods to fetch missing dependencies.", configurable = False),
    ],
    deps = [dep("deps", ["react_native_dependency_set", "react_native_codegen", "react_native_autolinking", "react_native_bundle"], "React Native packages, generated sources, module discovery, and optional release bundles.")],
    providers = ["react_native_apple_application"],
    capabilities = [
        capability("build", ["default", "app", "logs"]),
        capability("run", ["default"], ["app"]),
    ],
    tools = [_REACT_NATIVE_NODE_TOOL, _REACT_NATIVE_XCODE_TOOL, _REACT_NATIVE_BUNDLE_TOOL],
    examples = _REACT_NATIVE_EXAMPLE,
    impl = _react_native_apple_application_impl,
)

react_native_android_application = target_kind(
    docs = "Builds and runs a current React Native Android native project through its pinned Gradle wrapper, New Architecture code generation, CMake, Prefab, and Hermes.",
    resolver = lambda ctx: _dependency_inventory_partial(ctx, "react-native-native.v1"),
    resolver_metadata_only = True,
    attrs = _DEPENDENCY_INVENTORY_ATTRS + [
        attr("application_id", "string", required = True, docs = "Android application identifier.", configurable = False),
        attr("native_root", "string", default = "\"android\"", docs = "Package-relative Android project directory.", configurable = False),
        attr("module", "string", default = "\"app\"", docs = "Gradle application module.", configurable = False),
        attr("configuration", "string", default = "\"debug\"", docs = "Android build configuration.", configurable = True),
        attr("apk_path", "string", docs = "Optional package-relative Gradle application package output path for flavors or unsigned builds.", configurable = True),
        attr("architectures", "list<string>", default = "[]", docs = "Android native architectures built by CMake.", configurable = False),
        attr("exclude_srcs", "list<string>", default = "[]", docs = "Additional source patterns excluded while staging the native project.", configurable = False),
        attr("launch_activity", "string", docs = "Optional fully qualified activity launched by the run capability.", configurable = False),
        attr("metro_port", "int", default = "8081", docs = "Metro server port forwarded to the Android device by the run capability.", configurable = False),
        attr("node", "string", default = "\"node\"", docs = "Node.js executable.", configurable = False),
        attr("java", "string", default = "\"java\"", docs = "Java executable used to launch the pinned Gradle wrapper.", configurable = False),
        attr("adb", "string", default = "\"adb\"", docs = "Android Debug Bridge executable.", configurable = False),
        attr("adb_serial", "string", docs = "Optional Android Debug Bridge device serial selected by the run capability.", configurable = False),
        attr("android_sdk", "string", docs = "Android Software Development Kit root. Defaults to ANDROID_HOME.", configurable = False),
        attr("android_ndk", "string", docs = "Android Native Development Kit root. Defaults to ANDROID_NDK_HOME.", configurable = False),
        attr("allow_network", "bool", default = "false", docs = "Allow Gradle to fetch missing locked dependencies.", configurable = False),
        attr("gradle_args", "list<string>", default = "[]", docs = "Additional Gradle arguments.", configurable = True),
    ],
    deps = [dep("deps", ["react_native_dependency_set", "react_native_codegen", "react_native_autolinking", "react_native_bundle"], "React Native packages, generated sources, module discovery, and optional release bundles.")],
    providers = ["react_native_android_application"],
    capabilities = [
        capability("build", ["default", "apk", "logs"]),
        capability("run", ["default"], ["apk"]),
    ],
    tools = [_REACT_NATIVE_NODE_TOOL, _REACT_NATIVE_JAVA_TOOL, _REACT_NATIVE_ADB_TOOL],
    examples = _REACT_NATIVE_EXAMPLE,
    impl = _react_native_android_application_impl,
)

react_native_metro = target_kind(
    docs = "Runs the Metro development server against live workspace sources and a locked dependency installation so Fast Refresh observes JavaScript edits without rebuilding native applications.",
    attrs = [
        attr("port", "int", default = "8081", docs = "Metro server port.", configurable = False),
        attr("host", "string", default = "\"127.0.0.1\"", docs = "Metro server host.", configurable = False),
        attr("metro_config", "string", docs = "Optional package-relative Metro configuration merged with Struo dependency paths.", configurable = False),
        attr("reset_cache", "bool", default = "false", docs = "Clear Metro's transform cache before starting.", configurable = False),
        attr("node", "string", default = "\"node\"", docs = "Node.js executable.", configurable = False),
    ],
    deps = [dep("deps", ["react_native_dependency_set"], "Locked packages served by Metro.")],
    providers = ["react_native_metro"],
    capabilities = [capability("run", ["default"])],
    tools = [_REACT_NATIVE_NODE_TOOL],
    examples = _REACT_NATIVE_EXAMPLE,
    impl = _react_native_metro_impl,
)
