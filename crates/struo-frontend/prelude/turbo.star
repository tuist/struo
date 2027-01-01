_TURBO_NODE_TOOL = tool("node", executables = ["node"])

_TURBO_DEFAULT_TASKS = ["build", "test", "lint"]

_TURBO_ROOT_PACKAGE = "//"

_TURBO_CONFIG = [
    "package.json",
    "turbo.json",
    "turbo.jsonc",
    "package-lock.json",
    "npm-shrinkwrap.json",
    "pnpm-lock.yaml",
    "pnpm-workspace.yaml",
    "yarn.lock",
    ".yarnrc.yml",
    "bun.lock",
    "bun.lockb",
    ".npmrc",
    "tsconfig*.json",
]

_TURBO_PNPM_HOISTED = "node_modules/.pnpm/node_modules"

_TURBO_IGNORED_DIRS = ["node_modules", ".git", ".struo", ".turbo"]

def _turbo_attr(ctx, name, default):
    return _configured_attr(ctx, name, default)

def _turbo_node(ctx):
    requested = _turbo_attr(ctx, "node", "node")
    resolved = _resolve_host_executable(requested)
    if not resolved:
        fail(ctx["label"]["id"] + ": Node.js executable `" + requested + "` was not found")
    return resolved

def _turbo_env(node, cwd, host_path = False):
    return {"PATH": _javascript_task_path(node, cwd, host_path), "NO_COLOR": "1", "CI": "1"}

def _turbo_error(attribute, message):
    _diagnostic_fail("turbo.unsupported", attribute, message, "Use supported Turborepo 2 configuration or supply an explicitly reviewed graph_file snapshot")

def _turbo_json(path):
    decoded = json_decode(host_file_read(workspace_root() + "/" + path), comments = True, trailing_commas = True, capture_errors = True)
    if decoded["error"] or type(decoded["value"]) != "dict":
        _turbo_error(path, "Invalid Turborepo configuration: " + path)
    return decoded["value"]

def _turbo_config(directory):
    prefix = directory + "/" if directory else ""
    paths = [prefix + name for name in ["turbo.json", "turbo.jsonc"] if host_file_exists(workspace_root() + "/" + prefix + name)]
    if len(paths) > 1:
        _turbo_error("turbo.json", "Both turbo.json and turbo.jsonc exist in " + (directory or "."))
    return _turbo_json(paths[0]) if paths else None

def _turbo_validate_config(config, package):
    root_fields = ["$schema", "tasks", "extends", "globalDependencies", "globalEnv", "globalPassThroughEnv", "global", "futureFlags", "ui", "remoteCache", "envMode", "packageManager", "noUpdateNotifier", "concurrency", "cacheDir", "daemon", "dangerouslyDisablePackageManagerCheck"]
    package_fields = ["$schema", "tasks", "extends", "tags"]
    for key in config:
        if key not in (root_fields if package == "//" else package_fields):
            _turbo_error(key, "Unsupported Turborepo configuration field `" + key + "` in " + package)
    if config.get("envMode", "strict") != "strict":
        _turbo_error("envMode", "Loose environment mode cannot be represented by declared task environments")
    if type(config.get("tasks", {})) != "dict":
        _turbo_error("tasks", "Turborepo tasks must be an object")
    for name, definition in config.get("tasks", {}).items():
        if type(definition) != "dict":
            _turbo_error("tasks", "Task `" + name + "` must be an object")
        if package != "//" and "#" in name:
            _turbo_error("tasks", "Package configuration cannot contain qualified task `" + name + "`")
        for key, value in definition.items():
            if key in ["dependsOn", "outputs", "inputs", "env", "passThroughEnv", "tags"]:
                if value == None and key == "passThroughEnv":
                    continue
                if type(value) != "list" or any([type(item) != "string" for item in value]):
                    _turbo_error(key, "Task `" + name + "` requires string arrays; structured task settings are unsupported")
            elif key in ["cache", "persistent", "interactive", "interruptible", "extends"]:
                if type(value) != "bool":
                    _turbo_error(key, "Task `" + name + "` requires a boolean " + key)
            elif key in ["outputLogs", "description"]:
                if type(value) != "string":
                    _turbo_error(key, "Task `" + name + "` requires a string " + key)
            elif key == "envMode" and value == "strict":
                pass
            elif key == "with" and value == []:
                pass
            else:
                _turbo_error(key, "Unsupported task setting `" + key + "` in " + package + "#" + name)

def _turbo_global_config(config):
    flags = config.get("futureFlags") or {}
    if type(flags) != "dict":
        _turbo_error("futureFlags", "Future flags must be an object")
    for key, value in flags.items():
        if key not in ["globalConfiguration", "affectedUsingTaskInputs"] or type(value) != "bool":
            _turbo_error("futureFlags", "Unsupported Turborepo future flag `" + key + "`")
    global_config = config.get("global") or {}
    if type(global_config) != "dict":
        _turbo_error("global", "Global configuration must be an object")
    if global_config and not flags.get("globalConfiguration"):
        _turbo_error("global", "The global configuration object requires futureFlags.globalConfiguration")
    for key in global_config:
        if key not in ["inputs", "env", "passThroughEnv", "ui", "envMode", "cacheDir", "daemon", "concurrency", "noUpdateNotifier", "dangerouslyDisablePackageManagerCheck"]:
            _turbo_error("global", "Unsupported global configuration field `" + key + "`")
    if global_config.get("envMode", "strict") != "strict":
        _turbo_error("envMode", "Loose environment mode cannot be represented by declared task environments")
    for key in ["globalDependencies", "globalEnv", "globalPassThroughEnv"]:
        if flags.get("globalConfiguration") and key in config:
            _turbo_error(key, "Move `" + key + "` inside global when globalConfiguration is enabled")
    for source, keys in [(config, ["globalDependencies", "globalEnv", "globalPassThroughEnv"]), (global_config, ["inputs", "env", "passThroughEnv"])]:
        for key in keys:
            value = source.get(key)
            if value != None and (type(value) != "list" or any([type(item) != "string" for item in value])):
                _turbo_error(key, "Global task inputs and environments require string arrays")
    return global_config if flags.get("globalConfiguration") else {"env": config.get("globalEnv"), "passThroughEnv": config.get("globalPassThroughEnv")}

def _turbo_merge_definition(base, override):
    merged = dict(base) if override.get("extends", True) else {}
    for key, value in override.items():
        if type(value) == "list" and "$TURBO_EXTENDS$" in value:
            merged[key] = (merged.get(key) or []) + [item for item in value if item != "$TURBO_EXTENDS$"]
        else:
            merged[key] = value
    return merged

def _turbo_workspace_packages(root):
    manager = _javascript_package_manager()
    if manager not in ["npm", "pnpm", "yarn", "bun"]:
        _turbo_error("packageManager", "Unsupported workspace package manager: " + manager)
    workspace = {}
    if manager == "pnpm" and host_file_exists(workspace_root() + "/pnpm-workspace.yaml"):
        workspace = yaml_decode(host_file_read(workspace_root() + "/pnpm-workspace.yaml")) or {}
        patterns = workspace.get("packages") or []
    else:
        patterns = root.get("workspaces") or []
        if type(patterns) == "dict":
            patterns = patterns.get("packages") or []
    if type(patterns) != "list" or any([type(pattern) != "string" for pattern in patterns]):
        _turbo_error("workspaces", "Workspace packages must be declared by string globs")
    includes = []
    excludes = ["**/" + directory + "/**" for directory in _TURBO_IGNORED_DIRS] + [directory + "/**" for directory in _TURBO_IGNORED_DIRS]
    for pattern in patterns:
        if any([character in pattern for character in ["(", ")", "\\"]]) or pattern.startswith("/") or ".." in pattern.split("/"):
            _turbo_error("workspaces", "Unsupported workspace glob: " + pattern)
        for expanded in _turbo_expand_braces(pattern):
            if expanded.startswith("!"):
                excludes.append(expanded[1:].removesuffix("/") + "/package.json")
            else:
                includes.append(expanded.removesuffix("/") + "/package.json")
    packages = {"//": {"path": "", "manifest": root}}
    for file in sorted(glob(includes, exclude = excludes)) if includes else []:
        if file == "package.json":
            continue
        manifest = json_decode(host_file_read(workspace_root() + "/" + file))
        name = manifest.get("name")
        if not name:
            continue
        if name in packages:
            _turbo_error("workspaces", "Duplicate workspace package `" + name + "`")
        packages[name] = {"path": file.removesuffix("/package.json"), "manifest": manifest}
    return packages, workspace

def _turbo_link_workspaces(workspace):
    manager = _javascript_package_manager()
    if manager == "pnpm":
        configured = _turbo_config_flag(workspace_root() + "/.npmrc", "link-workspace-packages", "=")
        major = _turbo_package_manager_major()
        if not major.isdigit():
            _turbo_error("packageManager", "A pinned pnpm version is required to determine workspace linking")
        if int(major) >= 9 and "linkWorkspacePackages" in workspace:
            value = workspace["linkWorkspacePackages"]
            if value not in [True, False, "deep"]:
                _turbo_error("linkWorkspacePackages", "Unsupported workspace linking setting")
            configured = value != False
        return configured if configured != None else int(major) < 9
    if manager == "yarn" and host_file_exists(workspace_root() + "/.yarnrc.yml"):
        return (yaml_decode(host_file_read(workspace_root() + "/.yarnrc.yml")) or {}).get("enableTransparentWorkspaces", True)
    return True

def _turbo_internal_dependency(name, spec, package, packages, workspace, link):
    if spec.startswith("catalog:"):
        catalog = spec.removeprefix("catalog:")
        spec = (workspace.get("catalogs", {}).get(catalog, {}) if catalog else workspace.get("catalog", {})).get(name)
        if not spec:
            _turbo_error("dependencies", "Unresolved catalog dependency `" + name + "`")
    if not link and not spec.startswith("workspace:"):
        return None
    if spec.startswith("workspace:"):
        reference = spec.removeprefix("workspace:")
        if reference.endswith("@*") or reference.endswith("@^") or reference.endswith("@~"):
            name = reference.rsplit("@", 1)[0]
        elif "/" in reference:
            relative = _turbo_workspace_path(package["path"], reference)
            if relative == None:
                return None
            for candidate in [relative, _turbo_workspace_path("", reference)]:
                found = [key for key, item in packages.items() if item["path"] == candidate]
                if found:
                    return found[0]
            return None
        return name if name in packages else None
    if name not in packages:
        return None
    if spec.startswith("file:") or spec.startswith("link:"):
        return name if _turbo_workspace_path(package["path"], spec.split(":", 1)[1]) != None else None
    if spec.startswith("npm:"):
        spec = spec.removeprefix("npm:")
        if spec == name:
            return name if packages[name]["manifest"].get("version") else None
        if "@" in spec.removeprefix("@"):
            return None
    elif ":" in spec:
        return None
    if spec == "*":
        return name
    version = packages[name]["manifest"].get("version") or ""
    if not version:
        return None
    matches = _js_version_in_range(version, spec)
    if matches == None:
        _turbo_error("dependencies", "Unsupported workspace dependency range `" + name + "@" + spec + "`")
    return name if matches else None

def _turbo_environment(patterns, names):
    include = [pattern for pattern in patterns or [] if not pattern.startswith("!")]
    exclude = [pattern[1:] for pattern in patterns or [] if pattern.startswith("!")]
    return [name for name in names if any([_turbo_env_matches(pattern, name) for pattern in include]) and not any([_turbo_env_matches(pattern, name) for pattern in exclude])]

def _turbo_env_matches(pattern, name):
    if "\\" in pattern:
        _turbo_error("env", "Escaped environment wildcard patterns are unsupported")
    parts = pattern.split("*")
    if len(parts) == 1:
        return pattern == name
    if not name.startswith(parts[0]) or not name.endswith(parts[-1]):
        return False
    remaining = name[len(parts[0]):len(name) - len(parts[-1])] if parts[-1] else name[len(parts[0]):]
    for part in parts[1:-1]:
        index = remaining.find(part)
        if index < 0:
            return False
        remaining = remaining[index + len(part):]
    return len(name) >= len(parts[0]) + len(parts[-1])

def _turbo_environment_record(definition, names, inferred = []):
    configured = _turbo_environment(definition.get("env"), names)
    excluded = [pattern[1:] for pattern in definition.get("env") or [] if pattern.startswith("!")]
    inferred = [name for name in _turbo_environment(inferred, names) if not any([_turbo_env_matches(pattern, name) for pattern in excluded])]
    return {"specified": {"env": definition.get("env"), "passThroughEnv": definition.get("passThroughEnv")}, "configured": configured, "inferred": inferred, "passthrough": _turbo_environment(definition.get("passThroughEnv"), names)}

def _turbo_framework_env(manifest):
    dependencies = dict(manifest.get("dependencies") or {})
    dependencies.update(manifest.get("devDependencies") or {})
    dependencies.update(manifest.get("optionalDependencies") or {})
    frameworks = [
        (["astro"], ["PUBLIC_*"]),
        (["blitz"], ["NEXT_PUBLIC_*"]),
        (["react-scripts", "react-dev-utils"], ["REACT_APP_*"]),
        (["expo"], ["EXPO_PUBLIC_*"]),
        (["gatsby"], ["GATSBY_*"]),
        (["next"], ["NEXT_PUBLIC_*", "NEXT_DEPLOYMENT_ID"] + (["VERCEL_DEPLOYMENT_ID"] if host_env("VERCEL_SKEW_PROTECTION_ENABLED") == "1" else [])),
        (["nitropack", "nitropack-nightly", "nitro", "nitro-nightly"], ["NITRO_*", "SERVER_*", "AWS_APP_ID", "INPUT_AZURE_STATIC_WEB_APPS_API_TOKEN", "CLEAVR", "CF_PAGES", "FIREBASE_APP_HOSTING", "NETLIFY", "STORMKIT", "NOW_BUILDER", "ZEABUR", "RENDER"]),
        (["nuxt", "nuxt-edge", "nuxt3", "nuxt3-edge"], ["NUXT_*", "NUXT_ENV_*", "NITRO_*", "SERVER_*", "AWS_APP_ID", "INPUT_AZURE_STATIC_WEB_APPS_API_TOKEN", "CLEAVR", "CF_PAGES", "FIREBASE_APP_HOSTING", "NETLIFY", "STORMKIT", "NOW_BUILDER", "ZEABUR", "RENDER", "LAUNCH_EDITOR"]),
        (["@redwoodjs/core"], ["REDWOOD_ENV_*"]),
        (["@remix-run/dev", "@remix-run/react", "@remix-run/serve"], ["REMIX_*"]),
        (["@sanity/cli"], ["SANITY_STUDIO_*"]),
        (["solid-js", "solid-start"], ["VITE_*"]),
        (["@sveltejs/kit"], ["VITE_*", "PUBLIC_*"]),
        (["vite"], ["VITE_*"]),
        (["@vue/cli-service"], ["VUE_APP_*", "LAUNCH_EDITOR"]),
    ]
    for packages, patterns in frameworks:
        if (all([name in dependencies for name in packages]) if packages == ["solid-js", "solid-start"] else any([name in dependencies for name in packages])):
            return patterns
    return []

def _turbo_load_graph(ctx):
    graph_file = _turbo_attr(ctx, "graph_file", "")
    if graph_file:
        return json_decode(host_file_read(workspace_root() + "/" + graph_file))
    root = _turbo_read_package_json("")
    config = _turbo_config("") or {}
    _turbo_validate_config(config, "//")
    global_config = _turbo_global_config(config)
    if config.get("extends"):
        _turbo_error("extends", "Root configuration inheritance is unsupported")
    packages, workspace = _turbo_workspace_packages(root)
    for key in config.get("tasks", {}):
        if "#" in key and (len(key.split("#")) != 2 or key.split("#")[0] not in packages or not key.split("#")[1]):
            _turbo_error("tasks", "Qualified task names must identify an existing workspace package: " + key)
    if len(packages) == 1 and not root.get("workspaces") and not workspace.get("packages") and any(["#" not in key for key in config.get("tasks", {})]):
        _turbo_error("workspaces", "Single-package Turbo task graphs require an explicit root-task configuration or graph_file snapshot")
    link = _turbo_link_workspaces(workspace)
    direct = {}
    definitions = {}
    for name, package in packages.items():
        manifest = package["manifest"]
        dependencies = dict(manifest.get("devDependencies") or {})
        dependencies.update(manifest.get("optionalDependencies") or {})
        dependencies.update(manifest.get("dependencies") or {})
        direct[name] = sorted(_unique([dep for dep in [_turbo_internal_dependency(key, value, package, packages, workspace, link) for key, value in dependencies.items()] if dep and dep != name]))
        local = _turbo_config(package["path"]) if name != "//" else None
        if local != None:
            _turbo_validate_config(local, name)
            if local.get("extends") != ["//"]:
                _turbo_error("extends", "Package configuration must extend [\"//\"]: " + name)
        tasks = {}
        for key, value in config.get("tasks", {}).items():
            if "#" not in key and name != "//":
                tasks[key] = dict(value)
        for key, value in config.get("tasks", {}).items():
            if key.startswith(name + "#"):
                tasks[key.split("#", 1)[1]] = dict(value)
        for key, value in (local or {}).get("tasks", {}).items():
            tasks[key] = _turbo_merge_definition(tasks.get(key, {}), value)
        definitions[name] = tasks

    host_environment_sha256()
    names = json_decode(host_command([_turbo_node(ctx), "-e", "process.stdout.write(JSON.stringify(Object.keys(process.env).sort()))"], cwd = workspace_root(), max_output_bytes = 1024 * 1024))
    requested = _turbo_attr(ctx, "targets", _TURBO_DEFAULT_TASKS)
    defined = _unique([task for package in packages.values() for task in (package["manifest"].get("scripts") or {})])
    selected = [task for task in requested if task in defined] if requested else sorted(defined)
    pending = sorted([name + "#" + task for name, tasks in definitions.items() for task in tasks if task in selected])
    tasks = {}
    limit = len([task for value in definitions.values() for task in value]) + 1
    for _ in range(limit):
        if not pending:
            break
        next_pending = []
        for task_id in pending:
            if task_id in tasks:
                continue
            name, task = task_id.split("#", 1)
            if name not in definitions or task not in definitions[name]:
                _turbo_error("dependsOn", "Task dependency has no definition: " + task_id)
            definition = dict(definitions[name][task])
            if global_config.get("inputs"):
                patterns = []
                for pattern in global_config["inputs"]:
                    negated = pattern.startswith("!")
                    patterns.append(("!" if negated else "") + "$TURBO_ROOT$/" + (pattern[1:] if negated else pattern))
                definition["inputs"] = patterns + (definition.get("inputs") if "inputs" in definition else ["$TURBO_DEFAULT$"])
            dependencies = []
            for dep in definition.get("dependsOn") or []:
                if dep.startswith("^"):
                    dependencies.extend([package + "#" + dep[1:] for package in direct[name]])
                else:
                    dependencies.append(dep if "#" in dep else name + "#" + dep)
            dependencies = sorted(_unique(dependencies))
            inferred = _turbo_framework_env(packages[name]["manifest"])
            if host_env("TURBO_CI_VENDOR_ENV_KEY"):
                inferred.append("!" + host_env("TURBO_CI_VENDOR_ENV_KEY") + "*")
            inferred.extend([pattern for pattern in global_config.get("env") or [] if pattern.startswith("!")])
            tasks[task_id] = {"taskId": task_id, "package": name, "task": task, "directory": packages[name]["path"], "command": (packages[name]["manifest"].get("scripts") or {}).get(task, "<NONEXISTENT>"), "dependencies": dependencies, "resolvedTaskDefinition": definition, "environmentVariables": _turbo_environment_record(definition, names, inferred)}
            next_pending.extend(dependencies)
        pending = next_pending
    complete = {}
    for _ in range(len(tasks) + 1):
        for task_id, task in tasks.items():
            if task_id not in complete and all([dep in complete for dep in task["dependencies"]]):
                complete[task_id] = True
                for dep in task["dependencies"]:
                    definition = tasks[dep]["resolvedTaskDefinition"]
                    if definition.get("persistent") and _turbo_runnable(tasks[task_id]):
                        _turbo_error("dependsOn", "Runnable task depends on persistent task: " + dep)
        if len(complete) == len(tasks):
            break
    if len(complete) != len(tasks):
        _turbo_error("dependsOn", "Cyclic Turborepo task dependencies")
    records = []
    for name, package in packages.items():
        closure = list(direct[name])
        seen = {}
        for _ in range(len(packages)):
            next_closure = []
            for dependency in closure:
                if dependency not in seen:
                    seen[dependency] = True
                    next_closure.extend(direct[dependency])
            closure = next_closure
            if not closure:
                break
        if name in seen:
            _turbo_error("dependencies", "Cyclic workspace dependencies: " + name)
        records.append({"name": name, "path": package["path"], "allDependencies": {"items": [{"name": dependency} for dependency in sorted(seen)]}})
    global_patterns = []
    for pattern in config.get("globalDependencies") or []:
        global_patterns.extend(_turbo_expand_braces(pattern))
    global_files = glob([pattern for pattern in global_patterns if not pattern.startswith("!")], exclude = [pattern[1:] for pattern in global_patterns if pattern.startswith("!")]) if global_patterns else []
    if host_file_exists(workspace_root() + "/.gitattributes"):
        global_files.append(".gitattributes")
    lockfiles = {"pnpm": ["pnpm-lock.yaml"], "npm": ["package-lock.json", "npm-shrinkwrap.json"], "yarn": ["yarn.lock"], "bun": ["bun.lock", "bun.lockb"]}.get(_javascript_package_manager(), [])
    if not any([host_file_exists(workspace_root() + "/" + path) for path in lockfiles]):
        global_files.append("package.json")
    return {"packages": records, "dry": {"tasks": [tasks[key] for key in sorted(tasks)], "globalCacheInputs": {"files": {path: "" for path in global_files}, "environmentVariables": _turbo_environment_record(global_config, names)}}}

def _turbo_sanitize(name):
    out = ""
    for ch in name.elems():
        if ch.isalnum() or ch == "_":
            out += ch
        else:
            out += "_"
    return out

def _turbo_target_name(package, task):
    return ("root" if package == _TURBO_ROOT_PACKAGE else _turbo_sanitize(package)) + "__" + _turbo_sanitize(task)

def _turbo_package_dir(directory):
    return "" if directory in ["", "."] else directory.removesuffix("/")

# Turbo reports globs relative to the package with `$TURBO_ROOT$` already
# resolved, as in `../../.env`. Globs only match normalized paths, so `.` and
# `..` segments are folded; a glob that leaves the workspace names nothing
# Struo can track and is dropped. The workspace root itself is `""`.
def _turbo_workspace_path(package_dir, path):
    if path.startswith("$TURBO_ROOT$/"):
        path = path.removeprefix("$TURBO_ROOT$/")
    elif package_dir:
        path = package_dir + "/" + path
    parts = []
    for part in path.split("/"):
        if part == "..":
            if not parts:
                return None
            parts.pop()
        elif part not in ["", "."]:
            parts.append(part)
    return "/".join(parts)

def _turbo_output(package_dir, pattern):
    negated = pattern.startswith("!")
    path = _turbo_workspace_path(package_dir, pattern[1:] if negated else pattern)
    return ("!" + path if negated else path) if path else None

# Turbo's globs accept `{a,b}` alternatives, which `glob` does not, so each is
# expanded into one pattern per alternative, innermost first.
def _turbo_expand_braces(pattern):
    done = []
    pending = [pattern]
    for _ in range(64):
        if not pending:
            break
        current = pending.pop()
        close = current.find("}")
        start = current.rfind("{", 0, close) if close >= 0 else -1
        if start < 0:
            done.append(current)
            continue
        for alternative in reversed(current[start + 1:close].split(",")):
            pending.append(current[:start] + alternative + current[close + 1:])
    return done + pending

# Like turbo, a literal input that names a directory stands for every file in it.
def _turbo_task_inputs(package_dir, patterns):
    out = []
    for pattern in patterns:
        if pattern.startswith("!") or pattern == "$TURBO_DEFAULT$":
            continue
        for expanded in _turbo_expand_braces(pattern):
            path = _turbo_workspace_path(package_dir, expanded)
            if path == None:
                continue
            if not path:
                out.append("**/*")
                continue
            out.append(path)
            if not any([character in path for character in "*?[".elems()]):
                out.append(path + "/**/*")
    return _unique(out)

# Turbo reports every variable name it hashes or passes through: exact names
# from `env` and `passThroughEnv`, plus the set variables matched by wildcard
# patterns and framework inference as `NAME=hash` entries.
def _turbo_env_names(variables):
    variables = variables or {}
    specified = variables.get("specified") or {}
    names = []
    for name in (specified.get("env") or []) + (specified.get("passThroughEnv") or []):
        if name and "*" not in name and not name.startswith("!"):
            names.append(name)
    for key in ["configured", "inferred", "passthrough"]:
        for entry in variables.get(key) or []:
            name = entry.split("=")[0]
            if name:
                names.append(name)
    return names

def _turbo_runnable(task):
    definition = task.get("resolvedTaskDefinition") or {}
    command = task.get("command") or ""
    return command and command != "<NONEXISTENT>" and not definition.get("persistent") and not definition.get("interactive")

# Tasks without a script, such as transit nodes, are not targets. Their
# dependents depend on the nearest runnable tasks behind them instead.
def _turbo_runnable_dependencies(task, by_id):
    out = []
    seen = {}
    pending = task.get("dependencies") or []
    for _ in range(len(by_id) + 1):
        if not pending:
            break
        next_pending = []
        for task_id in pending:
            if task_id in seen or task_id not in by_id:
                continue
            seen[task_id] = True
            dependency = by_id[task_id]
            if _turbo_runnable(dependency):
                out.append("./" + _turbo_target_name(dependency["package"], dependency["task"]))
            elif not (dependency.get("resolvedTaskDefinition") or {}).get("persistent"):
                next_pending.extend(dependency.get("dependencies") or [])
        pending = next_pending
    return _unique(out)

def _turbo_read_package_json(directory):
    path = workspace_root() + "/" + (directory + "/" if directory else "") + "package.json"
    return json_decode(host_file_read(path)) if host_file_exists(path) else {}

# A boolean setting in `key = value` config such as `.npmrc` (ini: a bare key
# is true, values may be quoted, `#` and `;` start comments) or in
# `pnpm-workspace.yaml` (`key: value`, `#` comments). None when unset.
def _turbo_config_flag(path, name, separator):
    if not host_file_exists(path):
        return None
    value = None
    for line in host_file_read(path).split("\n"):
        line = line.strip()
        if not line or line[0] in "#;":
            continue
        parts = line.split(separator, 1)
        if parts[0].strip() != name:
            continue
        if len(parts) == 1:
            value = separator == "="
            continue
        text = parts[1].split(" #")[0].strip()
        if separator == "=":
            text = text.split(" ;")[0].strip()
        text = text.strip("\"'").strip().lower()
        if name == "link-workspace-packages" and text not in ["true", "false", "deep"]:
            _turbo_error(name, "Unsupported workspace linking setting")
        value = text == "true" or (name == "link-workspace-packages" and text == "deep")
    return value

def _turbo_package_manager_major():
    spec = _turbo_read_package_json("").get("packageManager") or ""
    return spec.split("@", 1)[1].split(".")[0] if "@" in spec else ""

# Turbo runs a task as `<package manager> run <task>`. npm, Bun, Yarn 1 and
# pnpm 9 or later then run the `pre` and `post` scripts around it; Yarn 2 or
# later and older pnpm do not, and each manager's own settings override that.
def _turbo_runs_lifecycle_scripts():
    root = workspace_root() + "/"
    manager = _javascript_package_manager()
    if manager == "yarn":
        major = _turbo_package_manager_major()
        if major:
            return major == "1"
        return not host_file_exists(root + ".yarnrc.yml")
    if manager == "pnpm":
        configured = _turbo_config_flag(root + ".npmrc", "enable-pre-post-scripts", "=")
        from_workspace = _turbo_config_flag(root + "pnpm-workspace.yaml", "enablePrePostScripts", ":")
        if from_workspace != None:
            configured = from_workspace
        if configured != None:
            return configured
        major = _turbo_package_manager_major()
        return not major.isdigit() or int(major) >= 9
    # Only npm skips `pre` and `post` scripts under `ignore-scripts`; pnpm and
    # Yarn 1 run them regardless, and Bun reads it for installs only.
    if manager == "npm":
        return not _turbo_config_flag(root + ".npmrc", "ignore-scripts", "=")
    return True

def _turbo_lifecycle_scripts(task, lifecycle):
    if not lifecycle:
        return {}
    scripts = _turbo_read_package_json(_turbo_package_dir(task.get("directory") or "")).get("scripts") or {}
    out = {}
    command = scripts.get(task["task"]) or ""
    pnpm = _javascript_package_manager() == "pnpm"
    for phase in ["pre", "post"]:
        script = scripts.get(phase + task["task"])
        # pnpm leaves out a hook the script already runs itself.
        if script and not (pnpm and (phase + task["task"]) in command):
            out[phase + "_command"] = script
    return out

def _turbo_workspace_resolver(ctx):
    graph = _turbo_load_graph(ctx)
    lifecycle = _turbo_runs_lifecycle_scripts()
    package_dirs = {}
    package_dependencies = {}
    for package in graph.get("packages") or []:
        name = package.get("name") or ""
        package_dirs[name] = _turbo_package_dir(package.get("path") or "")
        package_dependencies[name] = [
            item["name"]
            for item in ((package.get("allDependencies") or {}).get("items") or [])
            if item.get("name") and item["name"] != _TURBO_ROOT_PACKAGE and item["name"] != name
        ]
    dry = graph.get("dry") or {}
    global_inputs = dry.get("globalCacheInputs") or {}
    global_env = _turbo_env_names(global_inputs.get("environmentVariables"))
    global_files = sorted((global_inputs.get("files") or {}).keys())
    tasks = dry.get("tasks") or []
    by_id = {task["taskId"]: task for task in tasks}

    targets = []
    workspace_outputs = []
    for task in tasks:
        if not _turbo_runnable(task):
            continue
        package = task["package"]
        definition = task.get("resolvedTaskDefinition") or {}
        package_dir = _turbo_package_dir(task.get("directory") or "")
        input_patterns = definition.get("inputs") or []
        task_inputs = _turbo_task_inputs(package_dir, input_patterns)
        outputs = [output for output in [_turbo_output(package_dir, pattern) for pattern in definition.get("outputs") or []] if output]
        workspace_outputs.extend(_turbo_excludable_outputs(outputs, package_dir))
        if package == _TURBO_ROOT_PACKAGE:
            source_dirs = [""]
            other_packages = []
        else:
            linked = [package] + (package_dependencies.get(package) or [])
            source_dirs = _unique([package_dir] + [package_dirs[name] for name in linked if package_dirs.get(name)])
            other_packages = sorted([name for name, directory in package_dirs.items() if directory and name not in linked])
        targets.append({
            "name": _turbo_target_name(package, task["task"]),
            "kind": "turbo_test" if task["task"] == "test" else "turbo_task",
            "deps": _turbo_runnable_dependencies(task, by_id),
            "srcs": [(package_dir + "/**/*") if package_dir else "*"],
            "attrs": {
                "package": package,
                "task": task["task"],
                "_default_build": task["task"] == "build",
                "package_dir": package_dir,
                "command": task["command"],
                "outputs": outputs,
                "cache": definition.get("cache", True) != False,
                "source_dirs": source_dirs,
                "srcs_respect_gitignore": True,
                "other_packages": other_packages,
                "global_inputs": global_files,
                "task_inputs": task_inputs,
                "env_inherit": _unique(global_env + _turbo_env_names(task.get("environmentVariables"))),
                "_affected_srcs": [(directory + "/**") if directory else "**" for directory in source_dirs] + _TURBO_CONFIG + global_files,
                "_affected_extra_srcs": {
                    "include": task_inputs,
                    "exclude": _turbo_glob_exclusions(_turbo_task_inputs(package_dir, [pattern[1:] for pattern in input_patterns if pattern.startswith("!")])),
                },
            },
        })
        targets[-1]["attrs"].update(_turbo_lifecycle_scripts(task, lifecycle))
        if package == _TURBO_ROOT_PACKAGE:
            targets[-1]["attrs"]["workspace_package_dirs"] = sorted(_unique([directory for directory in package_dirs.values() if directory]))

    workspace_outputs = sorted(_unique(workspace_outputs))
    fingerprint_exceptions = sorted(_unique(
        [_turbo_glob_literal(path) for path in global_files] + [
            pattern for target in targets for pattern in target["attrs"]["task_inputs"]
        ],
    ))
    extra_srcs_exclude = _turbo_source_exclusions(workspace_outputs)
    for target in targets:
        attrs = target["attrs"]
        attrs["workspace_outputs"] = workspace_outputs
        if attrs["task_inputs"]:
            attrs["_affected_extra_srcs"]["exclude"].extend(extra_srcs_exclude)
        package_dir = attrs["package_dir"]
        if package_dir:
            target["attrs"]["srcs_exclude"] = [package_dir + "/" + name + "/**" for name in ["node_modules", "**/node_modules", ".turbo"]] + [
                output
                for output in _turbo_glob_exclusions(workspace_outputs)
                if output.startswith(package_dir + "/")
            ]
        if target["kind"] == "turbo_test" and _turbo_attr(ctx, "coverage_per_test", False):
            target["attrs"]["coverage_per_test"] = True
            target["attrs"]["coverage_sources"] = _turbo_attr(ctx, "coverage_sources", [])
    build_roots = [target["name"] for target in targets if target["attrs"]["_default_build"]]
    return {
        "targets": targets,
        "roots": build_roots,
        # Like turbo's root package `//`, the seed owns every file no task
        # reads, so a change to one selects no package's tests.
        "attrs": {
            "_default_build": bool(build_roots),
            "_default_test_roots": [target["name"] for target in targets if target["attrs"]["task"] == "test"],
            "_affected_srcs": ["**/*"],
            "srcs_ignore_exceptions": fingerprint_exceptions,
        },
    }

def _turbo_workspace_impl(ctx):
    return {
        "label_id": ctx["label"]["id"],
        "target_kind": "turbo_workspace",
        "turbo_workspace": True,
        "targets": ctx["deps"],
    }

# Runs one task's script and snapshots its outputs into a declared directory.
# Everything the action touches is either a declared input or a declared
# output, and the script does its own cleanup and log capture instead of
# relying on `clean_paths`, `create_dirs`, or stream redirection, so every
# remote execution provider can run it.
_TURBO_RUN = """
const fs = require('node:fs');
const path = require('node:path');
const { spawn } = require('node:child_process');
const spec = JSON.parse(process.argv[1]);
const root = process.cwd();

function globToRegExp(pattern) {
  let source = '';
  let braces = 0;
  for (let i = 0; i < pattern.length; i++) {
    const ch = pattern[i];
    if (ch === '*' && pattern[i + 1] === '*') {
      const slash = pattern[i + 2] === '/';
      source += slash ? '(?:.*/)?' : '.*';
      i += slash ? 2 : 1;
    } else if (ch === '*') source += '[^/]*';
    else if (ch === '?') source += '[^/]';
    else if (ch === '{') { braces++; source += '(?:'; }
    else if (ch === '}' && braces > 0) { braces--; source += ')'; }
    else if (ch === ',' && braces > 0) source += '|';
    else source += ch.replace(/[.+^$()|[\\]{}\\\\]/g, '\\\\$&');
  }
  return new RegExp('^' + source + '(?:/.*)?$');
}

function staticBase(pattern) {
  const parts = [];
  for (const part of pattern.split('/')) {
    if (/[*?{}[\\]]/.test(part)) break;
    parts.push(part);
  }
  return parts.join('/');
}

function walk(relative, visit, trees) {
  const normalized = relative.replace(/^\\.\\//, '');
  if (trees.has(normalized)) return;
  let stat;
  try { stat = fs.lstatSync(relative); } catch { return; }
  if (stat.isDirectory()) {
    for (const entry of fs.readdirSync(relative)) {
      if (!['node_modules', '.git', '.struo'].includes(entry)) walk(relative + '/' + entry, visit, trees);
    }
  } else {
    visit(normalized);
  }
}

function snapshotOutputs() {
  const include = spec.outputs.filter(p => !p.startsWith('!'));
  const exclude = spec.outputs.filter(p => p.startsWith('!')).map(p => globToRegExp(p.slice(1)));
  const trees = new Set();
  for (const pattern of include) {
    const base = staticBase(pattern);
    const whole = /^(.*)\\/\\*\\*(\\/\\*)?$/.exec(pattern);
    if (whole && whole[1] === base && base
        && !spec.outputs.some(p => p.startsWith('!') && p.slice(1).startsWith(base + '/'))
        && fs.existsSync(base) && fs.lstatSync(base).isDirectory()) {
      trees.add(base);
    }
  }
  const entries = [...trees].map(base => ({ path: base, kind: 'tree' }));
  const matchers = new Map();
  for (const pattern of include) {
    const matcher = globToRegExp(pattern);
    const base = staticBase(pattern) || '.';
    if (trees.has(base) || entries.some(entry => base.startsWith(entry.path + '/'))) continue;
    if (!matchers.has(base)) matchers.set(base, []);
    matchers.get(base).push(matcher);
  }
  const files = new Set();
  for (const [base, patterns] of matchers) {
    walk(base, file => {
      if (patterns.some(regexp => regexp.test(file)) && !exclude.some(regexp => regexp.test(file))) files.add(file);
    }, trees);
  }
  for (const file of [...files].sort()) entries.push({ path: file, kind: 'file' });
  fs.mkdirSync(path.join(spec.snapshot, 'files'), { recursive: true });
  entries.forEach((entry, index) => {
    fs.cpSync(entry.path, path.join(spec.snapshot, 'files', String(index)), { recursive: true, verbatimSymlinks: true });
  });
  fs.writeFileSync(path.join(spec.snapshot, 'manifest.json'), JSON.stringify(entries));
}

// The task reads its dependencies' outputs in their packages. A remote worker
// receives only the snapshots, and a checkout can still hold what an older
// build wrote, so write every file that is missing or different. Like turbo,
// leave other files alone.
function sameFile(source, target) {
  const [a, b] = [fs.lstatSync(source), fs.lstatSync(target, { throwIfNoEntry: false })];
  if (!b) return false;
  if (a.isSymbolicLink()) return b.isSymbolicLink() && fs.readlinkSync(source) === fs.readlinkSync(target);
  return b.isFile() && a.size === b.size && (a.mode & 0o111) === (b.mode & 0o111)
    && fs.readFileSync(source).equals(fs.readFileSync(target));
}
let copies = 0;
function unpack(source, target) {
  if (fs.lstatSync(source).isDirectory()) {
    if (!fs.lstatSync(target, { throwIfNoEntry: false })?.isDirectory()) fs.rmSync(target, { force: true });
    fs.mkdirSync(target, { recursive: true });
    for (const entry of fs.readdirSync(source)) unpack(path.join(source, entry), path.join(target, entry));
  } else if (!sameFile(source, target)) {
    // Renamed into place, so a task running in parallel never reads half a file.
    const copy = path.join('.struo/out', 'turbo-unpack-' + process.pid + '-' + copies++);
    if (fs.lstatSync(source).isSymbolicLink()) fs.symlinkSync(fs.readlinkSync(source), copy);
    else fs.copyFileSync(source, copy);
    fs.mkdirSync(path.dirname(target), { recursive: true });
    if (fs.lstatSync(target, { throwIfNoEntry: false })?.isDirectory()) fs.rmSync(target, { recursive: true });
    fs.renameSync(copy, target);
  }
}
for (const snapshot of spec.restore) {
  const manifest = path.join(snapshot, 'manifest.json');
  if (!fs.existsSync(manifest)) continue;
  JSON.parse(fs.readFileSync(manifest, 'utf8')).forEach((entry, index) => {
    unpack(path.join(snapshot, 'files', String(index)), entry.path);
  });
}
for (const stale of [spec.snapshot, spec.results, spec.log]) {
  if (stale) fs.rmSync(stale, { recursive: true, force: true });
}

let log = null;
if (spec.log) {
  fs.mkdirSync(path.dirname(spec.log), { recursive: true });
  log = fs.openSync(spec.log, 'w');
}
const started = performance.now();
// Like `npm run`, each lifecycle script runs in its own shell, and the first
// that fails stops the rest.
const steps = spec.steps;
function runStep(index) {
  const step = steps[index];
  const child = spawn(step.command, {
    cwd: path.join(root, spec.cwd), shell: true,
    env: { ...process.env, npm_lifecycle_event: step.event },
    stdio: ['ignore', log === null ? 'inherit' : 'pipe', log === null ? 'inherit' : 'pipe'],
  });
  if (log !== null) {
    for (const [stream, target] of [[child.stdout, process.stdout], [child.stderr, process.stderr]]) {
      stream.on('data', chunk => { fs.writeSync(log, chunk); target.write(chunk); });
    }
  }
  child.on('error', error => { console.error(error); process.exitCode = 1; });
  child.on('close', (code, signal) => {
    if (!signal && code === 0 && index + 1 < steps.length) return runStep(index + 1);
    finish(code, signal);
  });
}
runStep(0);
function finish(code, signal) {
  if (log !== null) fs.closeSync(log);
  const status = signal ? 1 : (code ?? 1);
  if (spec.results) {
    const state = status === 0 ? 'passed' : 'failed';
    fs.writeFileSync(spec.results, JSON.stringify({
      schema: 'struo.test_results.v1', target: spec.target,
      runner: { type: 'turbo', metadata: { unit: 'suite' } }, status: state,
      summary: { total: 1, passed: status === 0 ? 1 : 0, failed: status === 0 ? 0 : 1, skipped: 0, flaky: 0 },
      cases: [{ id: spec.target + '::suite', name: spec.task_id, suite: spec.target,
        status: state, attempts: [{ status: state, duration_ms: Math.round(performance.now() - started) }],
        runner_metadata: { unit: 'suite' } }],
      artifacts: { logs: [spec.log], native_results: [] },
    }));
  }
  if (status === 0 && spec.snapshot) snapshotOutputs();
  if (signal) process.kill(process.pid, signal);
  process.exitCode = status;
}
"""

def turbo_restore_outputs(ctx):
    snapshot = ctx["args"]["snapshot"]
    entries = json_decode(host_file_read(workspace_root() + "/" + snapshot + "/manifest.json"))
    for index in range(len(entries)):
        entry = entries[index]
        source = snapshot + "/files/" + str(index)
        copy_path(
            source,
            entry["path"],
            kind = entry["kind"],
            inputs = [source],
            identifier = "turbo-restore-" + str(index),
        )

def _turbo_static_base(pattern):
    parts = []
    for part in pattern.split("/"):
        if any([character in part for character in "*?[{".elems()]):
            break
        parts.append(part)
    return "/".join(parts)

# Turbo outputs may carve sources back out, as in `["*/**", "!src/**"]`.
# Glob exclusions cannot express that, so an output whose fixed part is the
# package directory itself is not excluded when a negation lies inside it;
# what it matches stays an input unless git ignores it. An output under its
# own directory, such as `.next/**` beside `!.next/cache/**`, is still
# excluded whole.
def _turbo_excludable_outputs(outputs, package_dir):
    negated = [_turbo_static_base(output[1:]) for output in outputs if output.startswith("!")]
    out = []
    for output in outputs:
        if output.startswith("!"):
            continue
        base = _turbo_static_base(output)
        if not _turbo_path_within(package_dir, base) or not any([_turbo_path_within(other, base) for other in negated]):
            out.append(output)
    return out

def _turbo_path_within(path, directory):
    return not directory or path == directory or path.startswith(directory + "/")

def _turbo_glob_exclusions(patterns):
    out = []
    for pattern in patterns:
        out.append(pattern)
        if pattern.endswith("/**"):
            out.append(pattern + "/*")
        elif not pattern.endswith("/**/*"):
            out.append(pattern + "/**/*")
    return out

def _turbo_source_exclusions(outputs):
    return _turbo_glob_exclusions(outputs) + ["**/" + name + "/**/*" for name in _TURBO_IGNORED_DIRS] + [name + "/**/*" for name in _TURBO_IGNORED_DIRS]

def _turbo_rewritten_inputs(inputs, outputs):
    expanded = [part for output in outputs for part in _turbo_expand_braces(output)]
    return _rewritten_task_inputs(
        inputs,
        _turbo_glob_exclusions([output for output in expanded if not output.startswith("!")]),
        _turbo_glob_exclusions([output[1:] for output in expanded if output.startswith("!")]),
    )

def _turbo_glob_literal(path):
    return "".join([("[" + character + "]") if character in "[]*?" else character for character in path.elems()])

# Turbo hashes every tracked file, even one an ignore rule matches, while
# `glob`'s `ignore_files` drops it. The tracked set does not change during a
# run, so one listing serves every target, including a workspace nested in a
# larger repository. Returns `None` when the workspace has a `.git` that git
# cannot read, such as one with dubious ownership, so the caller keeps ignored
# files rather than miss tracked ones.
def _turbo_tracked_but_ignored(source_dirs, excluded):
    unreadable = None if host_path_exists(workspace_root() + "/.git") else []
    if not host_which_optional("git"):
        return unreadable
    probe = host_command(["git", "rev-parse", "--is-inside-work-tree"], cwd = workspace_root(), check = False)
    if probe.strip() != "true":
        return unreadable
    listing = host_command(
        ["git", "ls-files", "-z", "--cached", "--ignored", "--exclude-standard", "--", "."],
        cwd = workspace_root(),
        max_output_bytes = 1 << 26,
    )
    paths = [path for path in listing.split("\0") if path]
    out = []
    for directory in source_dirs:
        inside = [_turbo_glob_literal(path) for path in paths if _turbo_path_within(path, directory)]
        if inside:
            out.extend(glob(inside, exclude = excluded))
    return out

def _turbo_manifest_inputs(directories):
    root = workspace_root()
    windows = host_os() == "windows"
    canonical_root = host_path_canonicalize(root)
    if windows:
        canonical_root = canonical_root.replace("\\", "/")
    canonical_root = canonical_root.rstrip("/")
    inputs = []
    for directory in directories:
        manifest = _turbo_workspace_path(directory, "package.json")
        if not manifest or not host_file_exists(root + "/" + manifest):
            continue
        current = manifest
        for _ in range(41):
            parent = current.rpartition("/")[0]
            resolved_parent = host_path_canonicalize(root + "/" + parent)
            if windows:
                resolved_parent = resolved_parent.replace("\\", "/")
            expected_parent = canonical_root + "/" + parent
            if resolved_parent.rstrip("/") != expected_parent.rstrip("/"):
                fail("Turborepo manifest must not traverse a symbolic link directory: " + manifest)
            inputs.append(current)
            link = host_symlink_target(root + "/" + current)
            if not link:
                break
            if windows:
                link = link.replace("\\", "/")
            if link.startswith("/") or "\\" in link or (windows and ":" in link):
                fail("Turborepo manifest needs a portable workspace-relative symbolic link: " + manifest)
            entered_directory = False
            for part in link.split("/"):
                if part == ".." and entered_directory:
                    fail("Turborepo manifest symbolic link cannot backtrack through a directory: " + manifest)
                if part not in ["", ".", ".."]:
                    entered_directory = True
            current = _turbo_workspace_path(parent, "./" + link)
            if not current:
                fail("Turborepo manifest symbolic link leaves the workspace: " + manifest)
    return inputs

def _turbo_inputs(ctx):
    outputs = _turbo_attr(ctx, "workspace_outputs", []) or _turbo_excludable_outputs(_turbo_attr(ctx, "outputs", []), _turbo_attr(ctx, "package_dir", ""))
    excluded = _turbo_source_exclusions(outputs)
    source_dirs = _turbo_attr(ctx, "source_dirs", [])
    sources = []
    for directory in source_dirs:
        sources.append((directory + "/**/*") if directory else "**/*")
    dependencies = []
    implicit_module_dirs = [directory + "/node_modules" for directory in source_dirs if directory]
    for pattern in _turbo_attr(ctx, "dependencies", ["node_modules/**/*"]):
        if pattern in ["node_modules/**", "node_modules/**/*"]:
            implicit_module_dirs.append("node_modules")
        else:
            dependencies.append(pattern + "/*" if pattern.endswith("/**") else pattern)
    # Package managers link workspace packages into node_modules, including
    # pnpm's hidden `.pnpm/node_modules`. Links to packages whose files are not
    # inputs would dangle on a remote worker.
    unlinked = []
    for name in _turbo_attr(ctx, "other_packages", []):
        unlinked.extend(["node_modules/" + name, "**/node_modules/" + name])
    dependency_excludes = unlinked + _javascript_node_modules_state_excludes()
    nitro_scratch = [directory + "/.nitro" for directory in implicit_module_dirs]
    tracked_but_ignored = _turbo_tracked_but_ignored(source_dirs, excluded)
    return _unique(
        # Turbo hashes a package's tracked files plus its untracked files git
        # does not ignore, so build leftovers such as `tsconfig.tsbuildinfo`
        # are not inputs. Files a task's turbo.json `inputs` name, such as
        # `.env*`, are hashed whether git ignores them or not.
        glob(sources, exclude = excluded, ignore_files = [] if tracked_but_ignored == None else [".gitignore"]) +
        (tracked_but_ignored or []) +
        _file_globs(_turbo_attr(ctx, "task_inputs", []), exclude = excluded) +
        # Turbo always hashes the package manifest, even when a build also
        # regenerates it and declares it as an output.
        _turbo_manifest_inputs(_unique([_turbo_attr(ctx, "package_dir", "")] + source_dirs + _turbo_attr(ctx, "workspace_package_dirs", []))) +
        _file_globs(_turbo_attr(ctx, "config", _TURBO_CONFIG)) +
        _file_globs(_turbo_attr(ctx, "global_inputs", [])) +
        glob(dependencies, exclude = dependency_excludes) +
        glob([directory + "/**/*" for directory in implicit_module_dirs], exclude = dependency_excludes + _turbo_glob_exclusions(nitro_scratch)),
    )

def _turbo_task_impl(ctx, is_test = False):
    package = _turbo_attr(ctx, "package", "")
    task = _turbo_attr(ctx, "task", "")
    command = _turbo_attr(ctx, "command", "")
    if not package or not task:
        fail(ctx["label"]["id"] + ": turbo tasks require `package` and `task` attributes")
    task_id = package + "#" + task
    outputs = _turbo_attr(ctx, "outputs", [])
    cacheable = _turbo_attr(ctx, "cache", True)
    provider = {
        "label_id": ctx["label"]["id"],
        "target_kind": "turbo_test" if is_test else "turbo_task",
        "turbo_package": package,
        "turbo_task_name": task,
        "outputs": outputs,
    }
    if ctx["verb"] != "build" and not is_test:
        return provider
    if not command:
        fail(ctx["label"]["id"] + ": turbo task `" + task_id + "` has no script to run")

    dependency_artifacts = _unique([path for dep in ctx["deps"] for path in dep.get("artifact_inputs", [])])
    inputs = _unique(_turbo_inputs(ctx) + dependency_artifacts)

    package_dir = _turbo_attr(ctx, "package_dir", "")
    node = _turbo_node(ctx)
    env = _turbo_env(node, package_dir)
    # Turbo runs scripts through the package manager, and pnpm's `.bin` shims
    # point NODE_PATH at its hoisted dependencies, which code outside every
    # package's `node_modules` chain, such as a bundle a test writes to a
    # temporary directory, resolves through. Struo sets it for the whole
    # script, so a plain `node` command also sees them.
    if host_path_exists(workspace_root() + "/" + _TURBO_PNPM_HOISTED):
        env["NODE_PATH"] = execution_path(_TURBO_PNPM_HOISTED)
    for name in _turbo_attr(ctx, "env_inherit", []):
        value = host_env(name)
        if value:
            env[name] = value
    for name, value in _turbo_attr(ctx, "env", {}).items():
        env[name] = value
    if is_test and _turbo_attr(ctx, "coverage_per_test", False):
        if outputs:
            fail("Turborepo coverage requires a native Jest or Vitest command without task outputs")
        provider.update(_javascript_task_coverage(ctx, command, package_dir or ".", inputs, env, "turbo_test"))
        provider["artifact_inputs"] = dependency_artifacts
        return provider
    node_version = host_command([node, "--version"]).strip()

    snapshot = declare_output("turbo-outputs") if outputs and cacheable else None
    action_outputs = [snapshot] if snapshot else []
    provider["artifact_inputs"] = dependency_artifacts + action_outputs
    steps = [
        {"command": script, "event": event}
        for script, event in [
            (_turbo_attr(ctx, "pre_command", ""), "pre" + task),
            (command, task),
            (_turbo_attr(ctx, "post_command", ""), "post" + task),
        ]
        if script
    ]
    spec = {
        "steps": steps,
        "cwd": package_dir or ".",
        "outputs": outputs,
        "snapshot": snapshot,
        "restore": dependency_artifacts,
        "task_id": task_id,
    }
    if is_test:
        test_dir = _test_output_dir(ctx)
        results = test_dir + "/test_results.json"
        log = test_dir + "/turbo.log"
        spec.update({"results": results, "log": log, "target": ctx["label"]["id"]})
        action_outputs = action_outputs + [results, log]
        argv = [node, "-e", _TURBO_RUN, _json_encode(spec)]
        provider["affected_inputs"] = inputs
        provider["test_discovery_inputs"] = inputs
        provider["test_info"] = {
            "schema": "struo.test_info.v1", "target": ctx["label"]["id"],
            "runner": {"type": "turbo", "display_name": "Turborepo", "metadata": {"unit": "suite"}},
            "command": {"argv": argv, "env": env, "cwd": "."},
            "outputs": {"results": results, "logs": [log], "native_results": [], "coverage": []},
            "listing": {"supported": False, "strategy": "unsupported"},
            "filtering": {"case_filtering": "unsupported"},
            "sharding": {"supported": False, "granularity": "target"},
            "retries": {"supported": False, "default_attempts": 1},
            "execution": {"cacheable": cacheable, "run_from_workspace_root": True},
            "labels": [], "metadata": {},
        }
        if ctx["verb"] not in ["build", "test"]:
            return provider

    run_action(
        display_name = "Run Turborepo task · " + task_id,
        presentation = _action_metadata(context = [_action_context("turbo.task", task_id)]),
        source_files = _action_source_files(inputs),
        argv = [node, "-e", _TURBO_RUN, _json_encode(spec)],
        inputs = inputs,
        rewritten_inputs = _turbo_rewritten_inputs(inputs, outputs) if cacheable else [],
        outputs = action_outputs,
        env = env,
        cwd = ".",
        cacheable = cacheable,
        toolchain_identity = "struo.turbo.task.v1\x00" + node + "\x00" + node_version,
        identifier = ctx["label"]["id"] + ":turbo-task",
    )
    if snapshot:
        expand_actions(
            implementation = "turbo_restore_outputs",
            inputs = [snapshot + "/manifest.json"],
            outputs = [],
            args = {"snapshot": snapshot},
        )
    return provider

def _turbo_test_impl(ctx):
    return _turbo_task_impl(ctx, is_test = True)

turbo_workspace = target_kind(
    docs = "Turborepo workspace seed. Struo reads workspace manifests and Turborepo 2 configuration directly, translates every runnable package task into a first-class target, and owns scheduling, caching, and remote execution without invoking turbo during graph loading.",
    attrs = [
        attr("node", "string", default = "\"node\"", docs = "Node.js executable name, absolute path, or workspace-relative path.", configurable = False),
        attr("targets", "list<string>", default = "[\"build\", \"test\", \"lint\"]", docs = "Turborepo task names to emit, together with the tasks they depend on. Names that no package defines are skipped. Defaults to build, test, and lint. Set an empty list to include every task.", configurable = False),
        attr("resolver_inputs", "list<string>", default = "[]", docs = "Package-relative text globs supplied to native integration resolution. Defaults to srcs when empty.", configurable = False),
        attr("graph_file", "string", default = "\"\"", docs = "Optional workspace-relative path to an explicitly supplied graph snapshot: a JSON object whose `packages` holds the items of `turbo query` packages (with `name`, `path`, and `allDependencies`) and whose `dry` holds the output of `turbo run --dry=json`. Struo reads this snapshot instead of resolving configuration. It is never a fallback for unsupported configuration.", configurable = False),
        attr("coverage_per_test", "bool", default = "false", docs = "Forward isolated coverage opt-in to generated native Jest or Vitest test command targets.", configurable = False),
        attr("coverage_sources", "list<string>", default = "[]", docs = "Product source globs forwarded to generated coverage-enabled test targets.", configurable = False),
        attr("_default_build", "bool", default = "true", docs = "Resolver-owned eligibility for targetless builds. False if no package has a build task.", configurable = False),
        attr("_default_test_roots", "list<string>", default = "[]", docs = "Resolver-owned first-party test target names for targetless test selection.", configurable = False),
        attr("_affected_srcs", "list<string>", default = "[]", docs = "Resolver-owned globs of the files the workspace seed owns in `struo query affected-tests`: every file, as turbo maps files outside every package to the root package. A file no task reads therefore selects no tests.", configurable = False),
        attr("srcs_ignore_exceptions", "list<string>", default = "[]", docs = "Resolver-owned workspace-relative globs that stay graph-fingerprint sources despite ignore rules, from `inputs` and `globalDependencies`.", configurable = False),
    ],
    resolver = _turbo_workspace_resolver,
    deps = [dep("deps", ["turbo_task"], "Turborepo tasks emitted by native integration discovery.")],
    providers = ["turbo_workspace"],
    verbs = [verb("build", [])],
    tools = [_TURBO_NODE_TOOL],
    examples = [
        example(
            "turbo-workspace-native-project",
            name = "Turborepo native integration seed",
            use_when = "Use this when a Turborepo workspace should derive build, test, and lint targets from turbo.json without redeclaring them in Struo.",
        ),
    ],
    impl = _turbo_workspace_impl,
)

def _turbo_task_inventory(ctx):
    if ctx["attr"].get("dependencies", ["node_modules/**/*"]) != ["node_modules/**/*"]:
        return _dependency_inventory_partial(ctx, "javascript-installed.v1")
    return _javascript_installed_inventory(ctx, _unique([""] + ctx["attr"].get("source_dirs", [])))

def _turbo_task_attrs():
    return _DEPENDENCY_INVENTORY_ATTRS + [
        attr("package", "string", required = True, docs = "Workspace package name, or `//` for a root task.", configurable = False),
        attr("task", "string", required = True, docs = "Turborepo task name, such as `build`, `test`, or `lint`.", configurable = False),
        attr("_default_build", "bool", default = "true", docs = "Resolver-owned opt-out from targetless `struo build` for tasks other than `build`. Explicit invocations and dependencies can still run them.", configurable = False),
        attr("command", "string", required = True, docs = "The package script the task runs, executed through the platform shell from `package_dir`.", configurable = False),
        attr("pre_command", "string", default = "\"\"", docs = "Resolver-owned `pre<task>` package script, run first in its own shell when the package manager runs lifecycle scripts: npm unless `.npmrc` sets `ignore-scripts`, Bun, Yarn 1, and pnpm 9 or later unless `enable-pre-post-scripts` says otherwise; pnpm skips a hook the script already runs. A failure stops the task.", configurable = False),
        attr("post_command", "string", default = "\"\"", docs = "Resolver-owned `post<task>` package script, run in its own shell after `command` succeeds, under the same rules as `pre_command`.", configurable = False),
        attr("package_dir", "string", default = "\"\"", docs = "Workspace-relative package directory. Empty for the workspace root.", configurable = False),
        attr("outputs", "list<string>", default = "[]", docs = "Workspace-relative output globs, with `!` negations. Existing matches are cached and restored; absent outputs are valid.", configurable = False),
        attr("cache", "bool", default = "true", docs = "False when turbo.json disables caching for the task. The action then always runs and its outputs are not restored.", configurable = False),
        attr("source_dirs", "list<string>", default = "[]", docs = "Workspace-relative directories whose files are action inputs: the package and its internal workspace dependencies. An empty string means the whole workspace.", configurable = False),
        attr("workspace_package_dirs", "list<string>", default = "[]", docs = "Resolver-owned package directories whose manifests remain inputs to root tasks even when declared as outputs.", configurable = False),
        attr("other_packages", "list<string>", default = "[]", docs = "Workspace packages outside `source_dirs`. Their `node_modules` links are left out of the inputs so no input links to undeclared files.", configurable = False),
        attr("workspace_outputs", "list<string>", default = "[]", docs = "Resolver-owned output globs of every task, excluded from source inputs. A pattern rooted at its package directory that a negated output of the same task carves into, such as `*/**` beside `!src/**`, is left out, so the files it matches stay inputs.", configurable = False),
        attr("srcs_exclude", "list<string>", default = "[]", docs = "Resolver-owned globs removed from `srcs`: the package's `node_modules` and `.turbo` directories and task outputs inside it. Test discovery and `struo query affected-tests` skip them.", configurable = False),
        attr("srcs_respect_gitignore", "bool", default = "false", docs = "Resolver-owned opt-in to filtering untracked sources through workspace .gitignore files in `struo query graph-fingerprint`, without changing source ownership.", configurable = False),
        attr("_affected_srcs", "list<string>", default = "[]", docs = "Resolver-owned globs of the files that select this task's tests in `struo query affected-tests`: the files of its package and of the workspace packages it depends on, the workspace configuration files, and turbo.json `globalDependencies`.", configurable = False),
        attr("_affected_extra_srcs", "map<string, list<string>>", default = "{}", docs = "Resolver-owned include and exclude globs for explicit task inputs that select downstream tests, even when deleted.", configurable = False),
        attr("task_inputs", "list<string>", default = "[]", docs = "Resolver-owned workspace-relative globs from the task's turbo.json `inputs`, without negations, `$TURBO_DEFAULT$`, and globs outside the workspace; a literal directory also contributes every file in it. Their matches are inputs even when git ignores them, as turbo hashes them; they do not narrow the other inputs.", configurable = False),
        attr("global_inputs", "list<string>", default = "[]", docs = "Workspace-relative files from turbo.json `globalDependencies`.", configurable = False),
        attr("node", "string", default = "\"node\"", docs = "Node.js executable that runs the task wrapper.", configurable = False),
        attr("dependencies", "list<string>", default = "[\"node_modules/**/*\"]", docs = "Installed package files required at execution time. The `node_modules` of each source directory are added.", configurable = False),
        attr("config", "list<string>", default = _json_encode(_TURBO_CONFIG), docs = "Workspace-level configuration inputs.", configurable = False),
        attr("env", "map<string, string>", default = "{}", docs = "User-supplied environment variables applied last.", configurable = True),
        attr("env_inherit", "list<string>", default = "[]", docs = "Host environment variables inherited by name, from turbo.json `env`, `passThroughEnv`, and their global forms.", configurable = False),
    ]

turbo_task = target_kind(
    docs = "One Turborepo package task. Struo runs the package script directly, caches its outputs, and can execute it remotely without `turbo run`.",
    attrs = _turbo_task_attrs(),
    resolver = _turbo_task_inventory,
    resolver_metadata_only = True,
    deps = [dep("deps", ["turbo_task"], "Upstream Turborepo tasks whose outputs this task depends on.")],
    providers = ["turbo_task"],
    verbs = [verb("build", [])],
    tools = [_TURBO_NODE_TOOL],
    examples = [
        example(
            "turbo-task",
            name = "Turborepo task",
            use_when = "Use this to schedule one Turborepo package task through Struo when the workspace is not covered by the `turbo` native project.",
        ),
    ],
    impl = _turbo_task_impl,
)

turbo_test = target_kind(
    docs = "One Turborepo test task, executed as a cacheable target-level suite with normalized results and logs.",
    resolver = _turbo_task_inventory,
    resolver_metadata_only = True,
    attrs = _turbo_task_attrs() + [
        attr("coverage_per_test", "bool", default = "false", docs = "Discover and isolate native cases for a single Jest or Vitest package script.", configurable = False),
        attr("coverage_sources", "list<string>", default = "[]", docs = "Product JavaScript or TypeScript source globs to instrument.", configurable = False),
    ],
    deps = [dep("deps", ["turbo_task"], "Prerequisite Turborepo tasks built before the test suite.")],
    providers = ["turbo_task", "struo_test_info"],
    verbs = [verb("build", []), verb("test", ["default", "test_results", "logs"]), verb("test-discovery", ["test_inventory"])],
    tools = [_TURBO_NODE_TOOL],
    examples = [example("turbo-test", name = "Turborepo test suite", use_when = "Run one Turborepo test script as a cacheable suite with normalized results.")],
    impl = _turbo_test_impl,
)

def _turbo_native_project(marker):
    return native_project(
        target_kind = "turbo_workspace",
        docs = "Recognizes a native Turborepo workspace from " + marker + " and emits `turbo_task` targets for each package's build, test, and lint tasks.",
        markers = [marker],
        target_name = "turbo",
        inputs = ["package.json", ".npmrc", ".yarnrc.yml", "pnpm-workspace.yaml", "pnpm-lock.yaml", "yarn.lock", "package-lock.json", "bun.lock", "**/package.json", "**/turbo.json", "**/turbo.jsonc"],
        # `.npmrc` and `.yarnrc.yml` often hold registry tokens, so graph
        # exports leave them out and lose their lifecycle-script settings.
        manifests = ["turbo.json", "turbo.jsonc", "pnpm-lock.yaml", "pnpm-workspace.yaml", "yarn.lock", "package-lock.json", "bun.lock", "**/package.json", "**/turbo.json", "**/turbo.jsonc"],
        exclude = _native_project_generated_dirs() + ["node_modules", "dist", ".turbo", ".next", "tmp"],
        input_exclude = ["node_modules", ".turbo", ".git", "dist", ".next", "tmp"],
        on_match = "stop",
        requires_tools = ["node"],
    )

turbo = _turbo_native_project("turbo.json")

turbo_jsonc = _turbo_native_project("turbo.jsonc")
