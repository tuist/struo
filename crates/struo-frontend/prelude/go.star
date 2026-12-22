_GO_TOOL = tool("go", executables = ["go"])

_GO_SHARED_BUILD_CACHE = ".struo/tmp/go-build-cache"

_GO_SOURCE_EXTENSIONS = [
    ".go",
    ".s",
    ".S",
    ".syso",
    ".c",
    ".cc",
    ".cpp",
    ".cxx",
    ".h",
    ".hh",
    ".hpp",
    ".hxx",
    ".inc",
    ".m",
    ".mm",
]

_GO_HEADER_EXTENSIONS = (".h", ".hh", ".hpp", ".hxx", ".inc")

def _go_attr(ctx, key, default):
    value = ctx["attr"].get(key)
    if value == None:
        return default
    return _go_resolve_select(value, _go_config_tokens(ctx), ctx["label"]["id"], key)

def _go_is_select(value):
    return type(value) == type({}) and len(value) == 1 and type(value.get("select")) == type({})

def _go_resolve_select(value, tokens, label_id, attr_name):
    if _is_concat_value(value):
        return _concat_resolved([_go_resolve_select(part, tokens, label_id, attr_name) for part in value["concat"]], label_id, attr_name)
    if _go_is_select(value):
        branches = value["select"]
        for token in tokens:
            if token in branches:
                return _go_resolve_select(branches[token], tokens, label_id, attr_name)
        fail(label_id + ": select() on `" + attr_name + "` has no matching Go configuration and no `default`")
    if type(value) == type([]):
        return [_go_resolve_select(item, tokens, label_id, attr_name) for item in value]
    if type(value) == type({}):
        return {key: _go_resolve_select(item, tokens, label_id, attr_name) for key, item in value.items()}
    return value

def _go_host_os():
    value = host_os()
    if value == "macos":
        return "darwin"
    return value

def _go_host_arch():
    value = host_arch()
    aliases = {
        "aarch64": "arm64",
        "x86": "386",
        "x86_64": "amd64",
    }
    if value in aliases:
        return aliases[value]
    return value

def _go_target_os(ctx):
    value = ctx["attr"].get("goos")
    if value and value != "auto":
        return value
    return _go_host_os()

def _go_target_arch(ctx):
    value = ctx["attr"].get("goarch")
    if value and value != "auto":
        return value
    return _go_host_arch()

def _go_config_tokens(ctx):
    goos = _go_target_os(ctx)
    goarch = _go_target_arch(ctx)
    return _configuration_tokens(ctx, [goos + "-" + goarch, goos, goarch])

def _go_trim_slashes(value):
    out = value.replace("\\", "/")
    while_guard = len(out) + 1
    for _ in range(while_guard):
        if not out.startswith("./"):
            break
        out = out[2:]
    for _ in range(while_guard):
        if not out.endswith("/"):
            break
        out = out[:len(out) - 1]
    return out

def _go_validate_workspace_path(path, description):
    normalized = _go_trim_slashes(path)
    if normalized.startswith("/") or (len(normalized) > 2 and normalized[1] == ":"):
        fail(description + " must be workspace-relative")
    for part in normalized.split("/"):
        if part == "..":
            fail(description + " must not escape the workspace")
    return normalized

def _go_default_module_root(ctx):
    return ctx["label"]["package"]

def _go_dependency_sets(deps):
    return [dep for dep in deps if dep.get("go_dependency_set")]

def _go_module_context(ctx):
    configured = ctx["attr"].get("module_root")
    configured = _go_validate_workspace_path(configured, "module_root") if configured else None
    sets = _go_dependency_sets(_go_all_deps(ctx))
    if len(sets) > 1:
        fail(ctx["label"]["id"] + ": Go targets accept at most one go_dependencies provider")
    if sets:
        dependency = sets[0]
        root = dependency.get("module_root") or ""
        if configured != None and configured != root:
            fail(ctx["label"]["id"] + ": module_root does not match the go_dependencies provider")
        return {
            "root": root,
            "manifest": dependency.get("manifest") or "",
            "sum_files": dependency.get("sum_files") or [],
            "vendor_manifest": dependency.get("vendor_manifest") or "",
            "vendor_dir": dependency.get("vendor_dir") or "",
            "module_cache": dependency.get("module_cache") or "",
            "workspace_file": dependency.get("workspace_file") or "",
            "inputs": dependency.get("transitive_sources") or [],
        }
    root = configured if configured != None else _go_default_module_root(ctx)
    return {
        "root": root,
        "manifest": _go_join(root, "go.mod"),
        "sum_files": [_go_join(root, "go.sum")],
        "vendor_manifest": _go_join(root, "vendor/modules.txt"),
        "vendor_dir": _go_join(root, "vendor"),
        "module_cache": "",
        "workspace_file": _go_attr(ctx, "go_work", ""),
        "inputs": [],
    }

def _go_join(root, path):
    if not root or root == ".":
        return path
    if not path:
        return root
    return root + "/" + path

def _go_cwd(module):
    return module["root"] or "."

def _go_relative_to_module(module, path):
    root = module["root"]
    if not root or root == ".":
        return path
    prefix = ""
    for part in root.split("/"):
        if part:
            prefix += "../"
    return prefix + path

def _go_package_arg(ctx, module):
    configured = _go_attr(ctx, "package", "") or _go_attr(ctx, "package_root", "")
    if configured:
        return configured
    package = ctx["label"]["package"]
    root = module["root"]
    if package == root:
        return "."
    if root and package.startswith(root + "/"):
        return "./" + package[len(root) + 1:]
    if not root and package:
        return "./" + package
    return "."

def _go_resolved_deps(ctx):
    out = []
    seen = {}
    roles = ctx.get("deps_by_role") or {}
    for role in ["deps", "embed", "cdeps", "target_under_test"]:
        values = roles.get(role)
        if values == None and role == "deps":
            values = ctx.get("deps") or []
        for dep in values or []:
            identity = dep.get("label_id") or dep.get("importpath") or str(dep)
            if identity not in seen:
                seen[identity] = True
                out.append(dep)
    return out

def _go_all_deps(ctx):
    return _go_resolved_deps(ctx)

def _go_embed_deps(ctx):
    return (ctx.get("deps_by_role") or {}).get("embed") or []

def _go_collect(deps, key, own = []):
    out = []
    out.extend(own)
    for dep in deps:
        out.extend(_transitive_list(dep.get(key)))
    return _unique(out)

def _go_source_inputs(ctx):
    return _filter_by_extensions(glob(ctx["srcs"]) + _file_globs(_go_attr(ctx, "headers", [])), _GO_SOURCE_EXTENSIONS)

def _go_embed_inputs(ctx):
    patterns = _go_attr(ctx, "embedsrcs", []) + _go_attr(ctx, "embed_srcs", [])
    return _file_globs(patterns)

def _go_data_inputs(ctx):
    return _file_globs(_go_attr(ctx, "data", []) + _go_attr(ctx, "resources", []))

def _go_existing_module_inputs(module):
    out = []
    for path in [module["manifest"], module["vendor_manifest"], module["workspace_file"]] + module["sum_files"]:
        if path and host_file_exists(workspace_root() + "/" + path):
            out.append(path)
    return out

def _go_build_inputs(ctx, module):
    deps = _go_all_deps(ctx)
    own = _go_source_inputs(ctx) + _go_embed_inputs(ctx)
    inputs = own + _go_collect(deps, "transitive_sources") + module["inputs"]
    inputs.extend(_go_existing_module_inputs(module))
    profile = _go_attr(ctx, "pgoprofile", "")
    if profile:
        inputs.append(_package_relative(ctx, profile))
    return _unique(inputs)

def _go_runtime_data(ctx):
    return _go_collect(_go_all_deps(ctx), "transitive_data", _go_data_inputs(ctx))

def _go_native_info(ctx):
    deps = [dep for dep in _go_all_deps(ctx) if dep.get("c_provider")]
    return {
        "headers": _go_collect(deps, "transitive_headers"),
        "include_dirs": _go_collect(deps, "transitive_include_dirs"),
        "quote_include_dirs": _go_collect(deps, "transitive_quote_include_dirs"),
        "system_include_dirs": _go_collect(deps, "transitive_system_include_dirs"),
        "framework_include_dirs": _go_collect(deps, "transitive_framework_include_dirs"),
        "defines": _go_collect(deps, "transitive_defines"),
        "static_libraries": _go_collect(deps, "transitive_static_libraries"),
        "dynamic_libraries": _go_collect(deps, "transitive_dynamic_libraries"),
        "linkopts": _go_collect(deps, "transitive_linkopts"),
        "data": _go_collect(deps, "transitive_data"),
    }

def _go_cgo_enabled(ctx):
    pure = _go_attr(ctx, "pure", "auto")
    if pure not in ["auto", "on", "off"]:
        fail(ctx["label"]["id"] + ": pure must be auto, on, or off")
    enabled = _go_attr(ctx, "cgo", False) or pure == "off"
    if pure == "on" and _go_attr(ctx, "cgo", False):
        fail(ctx["label"]["id"] + ": cgo cannot be true when pure is on")
    return enabled

def _go_configuration_env():
    return {"GOTOOLCHAIN": "local", "GOFLAGS": " ", "GOFIPS140": "off", "GO_TELEMETRY_CHILD": "2"}

def _go_configuration_file(path):
    state = {"path": path, "file": host_file_exists(path), "exists": host_path_exists(path)}
    if state["exists"]:
        state["canonical"] = host_path_canonicalize(path)
    if state["file"]:
        state["sha256"] = host_file_sha256(path)
    return state

def _go_configuration_settings(path, first_wins = False):
    values = {}
    if path and host_file_exists(path):
        for line in host_file_read(path).split("\n"):
            if "=" in line and line[0] >= "A" and line[0] <= "Z":
                key, value = line.split("=", 1)
                if not first_wins or key not in values:
                    values[key] = value
    return values

def _go_configuration_setting(name, user, installation):
    return host_env(name) or user.get(name, installation.get(name, ""))

def _go_configuration_policy(process, user, installation, selected_installation = ""):
    configured = process.get("GOROOT") or user.get("GOROOT") or ""
    root = configured or selected_installation
    if user.get("GOROOT") and process.get("GOROOT") and user["GOROOT"] != process["GOROOT"]:
        return None
    cgo = process.get("CGO_ENABLED") or user.get("CGO_ENABLED", installation.get("CGO_ENABLED", ""))
    return {
        "installation": root,
        "installation_policy": "explicit" if configured else ("selected-driver" if root else "unresolved"),
        "cgo": cgo if cgo in ["0", "1"] else "",
        "cgo_policy": "explicit" if cgo in ["0", "1"] else "native-default",
    }

def _go_configuration_snapshot(executable, cwd = None):
    platform = host_os()
    if platform not in ["linux", "macos"] or host_env("GODEBUG") or not host_file_exists(executable):
        return None
    directory = (cwd or workspace_root()).rstrip("/") or "/"
    if host_path_canonicalize(directory) != directory:
        return None
    canonical = host_path_canonicalize(executable)
    if not canonical.endswith("/bin/go"):
        return None
    root = _parent_dir(_parent_dir(canonical))
    config_root = host_env("XDG_CONFIG_HOME") or (host_env("HOME") + "/.config" if host_env("HOME") else "")
    if platform == "macos":
        config_root = host_env("HOME") + "/Library/Application Support" if host_env("HOME") else ""
    config = host_env("GOENV") or (config_root + "/go/env" if config_root else "")
    if not config or (config != "off" and not config.startswith("/")):
        return None
    user = _go_configuration_settings(config) if config != "off" else {}
    process = {name: host_env(name) for name in ["GOROOT", "CGO_ENABLED"]}
    policy = _go_configuration_policy(process, user, {}, selected_installation = root)
    if not policy:
        return None
    requested_root = policy["installation"]
    if requested_root != root or not host_path_exists(requested_root):
        return None
    if not host_read_dir(root + "/pkg/tool"):
        return None
    driver = requested_root + "/bin/go"
    if not host_file_exists(driver) or host_path_canonicalize(driver) != canonical:
        return None
    installation_file = requested_root + "/go.env"
    installation = _go_configuration_settings(installation_file, first_wins = True)
    policy = _go_configuration_policy(process, user, installation, selected_installation = root)
    files = [_go_configuration_file(path) for path in ([config] if config != "off" else []) + [installation_file]]
    inputs = [state["path"] for state in files if state["file"]]
    private_files = {"telemetry/mode": "off\n"}
    env = _go_configuration_env()
    env.update({"GOENV": config, "GOROOT": requested_root, "GO111MODULE": "off", "GOWORK": "off", "CGO_ENABLED": policy["cgo"] or "0", "CC": "struo-bootstrap-unused", "GCCGO": canonical, "TEST_TELEMETRY_DIR": "{{struo.command_files}}/telemetry"})
    identity = {"schema": "struo.go.bootstrap.v2", "executable": executable, "canonical": canonical, "installation": requested_root, "installation_canonical": root, "files": files, "private_files": private_files, "selection": policy, "policy": env}
    if policy["cgo_policy"] == "native-default":
        compiler = host_env("CC")
        if not compiler:
            path = host_env("PATH")
            if installation.get("CC") or not path:
                return None
            for entry in path.split(":"):
                if not entry.startswith("/") or (entry != "/" and [part for part in entry[1:].split("/") if part in ["", ".", ".."]]):
                    return None
            target = json_decode(host_cached_command([executable, "env", "-json", "GOOS", "GOARCH"], inputs = inputs, env = env, files = private_files, cwd = directory, identity = content_sha256(_json_encode(identity))))
            compiler_env = dict(env)
            compiler_env.update({"GOENV": "off", "CC": "", "GOOS": target["GOOS"], "GOARCH": target["GOARCH"]})
            compiler = json_decode(host_cached_command([executable, "env", "-json", "CC"], inputs = inputs, env = compiler_env, files = private_files, cwd = directory, identity = content_sha256(_json_encode(identity)))).get("CC") or ""
            if not compiler or "/" in compiler or compiler in [".", ".."]:
                return None
            resolved = host_path_executable(compiler, cwd = directory)
            if not resolved.startswith("/"):
                return None
            identity["compiler"] = {"name": compiler, "executable": resolved}
        env.update({"CGO_ENABLED": "auto", "CC": host_env("CC")})
    return {"identity": content_sha256(_json_encode(identity)), "env": env, "files": private_files, "inputs": inputs, "user": user, "installation": installation}

def _go_configuration_probe(executable, args, snapshot, cwd = None):
    if snapshot:
        return host_cached_command([executable] + args, inputs = snapshot["inputs"], env = snapshot["env"], files = snapshot["files"], cwd = cwd or workspace_root(), identity = snapshot["identity"])
    if cwd:
        return host_command([executable] + args, env = _go_configuration_env(), cwd = cwd)
    return host_command([executable] + args, env = _go_configuration_env())

def _go_configuration_workspace(snapshot, cwd):
    work = _go_configuration_setting("GOWORK", snapshot["user"], snapshot["installation"])
    if work == "off":
        return "off"
    if work and work != "auto":
        if not work.startswith("/"):
            fail("Go configuration requires GOWORK to be an absolute path or off")
        return work
    directory = cwd.rstrip("/") or "/"
    for _ in range(len(directory.split("/")) + 1):
        path = directory.rstrip("/") + "/go.work"
        if host_file_exists(path):
            return path
        parent = _parent_dir(directory) or "/"
        if parent == directory or parent == snapshot["env"]["GOROOT"]:
            break
        directory = parent
    return ""

def _go_configuration_values(executable, names, cwd = None):
    snapshot = _go_configuration_snapshot(executable, cwd = cwd)
    policy_names = ["GOPROXY", "GOPRIVATE", "GONOPROXY", "GONOSUMDB", "GOSUMDB", "GOINSECURE", "GOVCS"]
    if snapshot and not [name for name in names if name not in policy_names]:
        policy = {name: _go_configuration_setting(name, snapshot["user"], snapshot["installation"]) for name in policy_names}
        _go_check_proxy_credentials(policy, "Go configuration")
        if [value for value in policy.values() if "\n" in value]:
            snapshot = None
        else:
            settings = dict(snapshot["user"])
            settings.update(policy)
            snapshot["files"]["policy.env"] = "\n".join([name + "=" + settings[name] for name in sorted(settings)]) + "\n"
            snapshot["env"].update({"GOENV": "{{struo.command_files}}/policy.env", "CGO_ENABLED": "0", "CC": "struo-bootstrap-unused"})
    values = json_decode(_go_configuration_probe(executable, ["env", "-json"] + names, snapshot, cwd = cwd))
    if snapshot and "GOWORK" in names:
        values["GOWORK"] = _go_configuration_workspace(snapshot, cwd or workspace_root())
    return values

def _go_toolchain(ctx):
    recorded = ctx["attr"].get("_go_toolchain")
    if recorded:
        return recorded
    requested = _go_attr(ctx, "go", "")
    executable = _resolve_host_executable(requested) if requested else host_which("go")
    if not executable:
        fail(ctx["label"]["id"] + ": could not resolve the Go command")
    snapshot = _go_configuration_snapshot(executable)
    version = _go_configuration_probe(executable, ["version"], snapshot).strip()
    names = ["GOOS", "GOARCH", "GOROOT", "GOENV"] + ([] if snapshot else ["CC"])
    values = json_decode(_go_configuration_probe(executable, ["env", "-json"] + names, snapshot))
    goroot = values.get("GOROOT") or ""
    for path in [values.get("GOENV") or "", goroot + "/go.env" if goroot else ""]:
        if path and path != "off" and host_file_exists(path):
            host_file_sha256(path)
    compiler = (values.get("CC") or "").split()
    if compiler:
        host_which_optional(compiler[0])
    driver = goroot + ("/bin/go.exe" if host_os() == "windows" else "/bin/go")
    if not goroot or not host_file_exists(driver):
        fail(ctx["label"]["id"] + ": Go bootstrap requires an installed GOROOT with its native go driver; set GOROOT to that installation")
    sdk = []
    for name in host_read_dir(goroot):
        path = host_path_canonicalize(goroot + "/" + name)
        sdk.append([name, host_path_mode(path) if host_os() != "windows" else None, host_file_sha256(path) if host_file_exists(path) else host_tree_sha256(path)])
    identity = "struo.go.v2\x00" + executable + "\x00" + version + "\x00" + goroot + "\x00" + host_file_sha256(executable) + "\x00" + content_sha256(_json_encode(sdk))
    return {
        "go": executable,
        "version": version,
        "host_os": values.get("GOOS") or _go_host_os(),
        "host_arch": values.get("GOARCH") or _go_host_arch(),
        "goroot": values.get("GOROOT") or "",
        "identity": identity,
    }

def _go_action_env(ctx, module, scratch):
    env = {}
    for key, value in _go_attr(ctx, "env", {}).items():
        env[key] = value
    env["GOENV"] = "off"
    env["GOROOT"] = _go_toolchain(ctx)["goroot"]
    env["GOTOOLCHAIN"] = "local"
    env["GOPROXY"] = "off"
    env["GOSUMDB"] = "off"
    env["GOOS"] = _go_target_os(ctx)
    env["GOARCH"] = _go_target_arch(ctx)
    # Go's build cache is content-addressed, safe for concurrent processes,
    # and never changes what a build produces, so every Go action shares one.
    # A private cache per action rebuilt the standard library for each package.
    env["GOCACHE"] = execution_path(_GO_SHARED_BUILD_CACHE)
    env["GOMODCACHE"] = execution_path(module["module_cache"] or (scratch + "/modules"))
    env["TMPDIR"] = execution_path(scratch + "/tmp")
    if host_os() != "windows":
        # The go command's work directory must not lie inside the module:
        # -trimpath rewrites the module root first, which leaves the work
        # directory's random name in the file table of cgo-generated sources.
        env["GOTMPDIR"] = "/tmp"
    env["HOME"] = execution_path(scratch + "/home")
    workspace_file = module["workspace_file"]
    env["GOWORK"] = execution_path(workspace_file) if workspace_file else "off"
    cgo = _go_cgo_enabled(ctx)
    env["CGO_ENABLED"] = "1" if cgo else "0"
    if cgo:
        cc = _go_attr(ctx, "cc", "") or host_which("cc")
        cxx = _go_attr(ctx, "cxx", "") or host_which("c++")
        env["CC"] = cc
        env["CXX"] = cxx
        # The C compiler driver finds the assembler and linker on PATH.
        env["PATH"] = _go_tool_path([cc, cxx, host_which_optional("ld"), host_which_optional("as")])
        native = _go_native_info(ctx)
        cflags = []
        for include in native["include_dirs"] + native["quote_include_dirs"]:
            cflags.append("-I" + _go_relative_to_module(module, include))
        for include in native["system_include_dirs"]:
            cflags.append("-isystem " + _go_relative_to_module(module, include))
        for include in native["framework_include_dirs"]:
            cflags.append("-F" + _go_relative_to_module(module, include))
        for define in native["defines"]:
            cflags.append("-D" + define)
        cflags.extend(_go_attr(ctx, "cppopts", []))
        cflags.extend(_go_attr(ctx, "copts", []))
        cxxflags = cflags + _go_attr(ctx, "cxxopts", [])
        ldflags = []
        for library in native["static_libraries"] + native["dynamic_libraries"]:
            ldflags.append(_go_relative_to_module(module, library))
        ldflags.extend(native["linkopts"])
        ldflags.extend(_go_attr(ctx, "clinkopts", []))
        # Go's build cache does not track headers that cgo flags reach
        # outside a package directory, and every Go action shares one cache,
        # so their contents go into the flags that Go's cache key includes.
        headers = []
        for path in sorted(_unique(_go_build_inputs(ctx, module) + native["headers"])):
            if path.endswith(_GO_HEADER_EXTENSIONS) and host_file_exists(workspace_root() + "/" + path):
                headers.append(path + "=" + host_file_sha256(workspace_root() + "/" + path))
        if headers:
            env["CGO_CPPFLAGS"] = "-DSTRUO_CGO_HEADERS=" + content_sha256("\n".join(headers))
        if cflags:
            env["CGO_CFLAGS"] = " ".join(cflags)
        if cxxflags:
            env["CGO_CXXFLAGS"] = " ".join(cxxflags)
        if ldflags:
            env["CGO_LDFLAGS"] = " ".join(ldflags)
    return env

def _go_system_dirs():
    if host_os() == "windows":
        return []
    return ["/usr/bin", "/bin", "/usr/sbin", "/sbin"]

def _go_tool_path(tools):
    dirs = []
    for tool in tools:
        if tool and "/" in tool:
            dirs.append(tool[:tool.rfind("/")])
    return ":".join(_unique(dirs + _go_system_dirs()))

def _go_mod_flag(ctx, module):
    mode = _go_attr(ctx, "mod_mode", "vendor" if module["vendor_manifest"] else "readonly")
    if mode not in ["vendor", "readonly", "mod"]:
        fail(ctx["label"]["id"] + ": mod_mode must be vendor, readonly, or mod")
    if mode == "mod":
        fail(ctx["label"]["id"] + ": mod_mode = mod may fetch undeclared inputs; use vendor or readonly")
    return "-mod=" + mode

def _go_mode_enabled(ctx, name):
    value = _go_attr(ctx, name, "auto")
    if value not in ["auto", "on", "off"]:
        fail(ctx["label"]["id"] + ": " + name + " must be auto, on, or off")
    return value == "on"

def _go_common_build_args(ctx, module):
    args = [_go_mod_flag(ctx, module), "-buildvcs=false"]
    if _go_attr(ctx, "trimpath", True):
        args.append("-trimpath")
    tags = _unique(_go_attr(ctx, "tags", []) + _go_attr(ctx, "gotags", []) + _go_attr(ctx, "build_tags", []))
    if tags:
        args.append("-tags=" + ",".join(tags))
    gcflags = _go_attr(ctx, "gc_goopts", []) + _go_attr(ctx, "compiler_flags", [])
    if gcflags:
        args.append("-gcflags=all=" + " ".join(gcflags))
    asmflags = _go_attr(ctx, "assembler_flags", [])
    if asmflags:
        args.append("-asmflags=all=" + " ".join(asmflags))
    if _go_mode_enabled(ctx, "race"):
        args.append("-race")
    if _go_mode_enabled(ctx, "msan"):
        args.append("-msan")
    if _go_mode_enabled(ctx, "asan"):
        args.append("-asan")
    profile = _go_attr(ctx, "pgoprofile", "")
    if profile:
        args.append("-pgo=" + _go_relative_to_module(module, _package_relative(ctx, profile)))
    if _go_attr(ctx, "coverage", False) or _go_attr(ctx, "coverage_enabled", False) or _go_attr(ctx, "coverage_per_test", False):
        args.append("-cover")
        mode = _go_attr(ctx, "coverage_mode", "")
        if mode:
            args.append("-covermode=" + mode)
    return args

def _go_link_flags(ctx):
    flags = []
    flags.extend(_go_attr(ctx, "gc_linkopts", []))
    flags.extend(_go_attr(ctx, "linker_flags", []))
    flags.extend(_go_attr(ctx, "external_linker_flags", []))
    for key, value in sorted(_go_attr(ctx, "x_defs", {}).items()):
        flags.extend(["-X", key + "=" + value])
    if _go_attr(ctx, "strip", False):
        flags.extend(["-s", "-w"])
    link_mode = _go_attr(ctx, "link_mode", "")
    if link_mode and link_mode not in ["auto", "internal", "external"]:
        fail(ctx["label"]["id"] + ": link_mode must be auto, internal, or external")
    if link_mode and link_mode != "auto":
        flags.extend(["-linkmode", link_mode])
    static = _go_attr(ctx, "static", "auto")
    if static not in ["auto", "on", "off"]:
        fail(ctx["label"]["id"] + ": static must be auto, on, or off")
    if static == "on":
        flags.extend(["-linkmode", "external", "-extldflags", "-static"])
    link_style = _go_attr(ctx, "link_style", "static")
    if link_style not in ["static", "shared", "static_pic"]:
        fail(ctx["label"]["id"] + ": link_style must be static, static_pic, or shared")
    return flags

def _go_build_mode(ctx, default):
    mode = _go_attr(ctx, "build_mode", "") or _go_attr(ctx, "linkmode", "") or default
    if mode == "auto" or mode == "normal":
        mode = "exe"
    if mode not in ["archive", "exe", "pie", "plugin", "c-archive", "c-shared", "shared"]:
        fail(ctx["label"]["id"] + ": unsupported Go build mode `" + mode + "`")
    return mode

def _go_output_extension(ctx, mode):
    goos = _go_target_os(ctx)
    if mode in ["exe", "pie"]:
        return ".exe" if goos == "windows" else ""
    if mode in ["archive", "c-archive"]:
        return ".lib" if goos == "windows" else ".a"
    if mode == "plugin":
        return ".so"
    if mode in ["c-shared", "shared"]:
        if goos == "windows":
            return ".dll"
        if goos == "darwin":
            return ".dylib"
        return ".so"
    return ""

def _go_output_name(ctx, mode):
    explicit = _go_attr(ctx, "out", "")
    if explicit:
        return explicit
    name = _go_attr(ctx, "basename", "") or _go_attr(ctx, "output_name", "") or ctx["label"]["name"]
    extension = _go_output_extension(ctx, mode)
    if mode in ["archive", "c-archive", "c-shared", "shared"] and _go_target_os(ctx) != "windows" and not name.startswith("lib"):
        name = "lib" + name
    if extension and not name.endswith(extension):
        name += extension
    return name

def _go_replace_extension(path, extension):
    slash = -1
    dot = -1
    for index in range(len(path)):
        if path[index] == "/":
            slash = index
            dot = -1
        elif path[index] == ".":
            dot = index
    if dot > slash:
        return path[:dot] + extension
    return path + extension

def _go_action_identifier(ctx, name):
    return ctx["label"]["id"] + ":go-" + name

def _go_declared_build(ctx, mode, explicit_mode = True):
    module = _go_module_context(ctx)
    toolchain = _go_toolchain(ctx)
    output = declare_output(_go_output_name(ctx, mode))
    relative_output = _go_relative_to_module(module, output)
    scratch = ctx["scratch_dir"] + "/go-build"
    args = [toolchain["go"], "build"] + _go_common_build_args(ctx, module)
    if explicit_mode and mode != "exe":
        args.append("-buildmode=" + mode)
    if _go_attr(ctx, "link_style", "static") == "shared":
        args.append("-linkshared")
    link_flags = _go_link_flags(ctx)
    if link_flags:
        args.append("-ldflags=" + " ".join(link_flags))
    args.extend(["-o", relative_output, _go_package_arg(ctx, module)])
    inputs = _go_build_inputs(ctx, module)
    native = _go_native_info(ctx)
    inputs.extend(native["headers"] + native["static_libraries"] + native["dynamic_libraries"])
    outputs = [output]
    header = ""
    if mode in ["c-archive", "c-shared"]:
        header = _go_replace_extension(output, ".h")
        outputs.append(header)
    run_action(
        display_name = "Compile Go package · " + ctx["label"]["name"],
        history = _action_history(ctx, "go", "package.compile", [_go_target_os(ctx), _go_target_arch(ctx), mode]),
        presentation = _action_metadata(platforms = [_action_platform("go", _go_target_os(ctx) + "/" + _go_target_arch(ctx))], context = [_action_context("go.build_mode", mode), _action_context("go.cgo", "on" if _go_cgo_enabled(ctx) else "off", "cgo " + ("on" if _go_cgo_enabled(ctx) else "off"))]),
        source_files = _action_source_files(_go_source_inputs(ctx)),
        argv = args,
        inputs = _unique(inputs),
        outputs = outputs,
        clean_paths = [scratch],
        create_dirs = [_GO_SHARED_BUILD_CACHE, scratch + "/modules", scratch + "/tmp", scratch + "/home"],
        cwd = _go_cwd(module),
        env = _go_action_env(ctx, module, scratch),
        toolchain_identity = toolchain["identity"] + "\x00" + _go_target_os(ctx) + "\x00" + _go_target_arch(ctx),
        identifier = _go_action_identifier(ctx, "build"),
    )
    return (output, header, inputs, native, toolchain, module)

def _go_base_provider(ctx, kind, output, source_inputs, native):
    sources = _unique(_go_source_inputs(ctx) + _go_embed_inputs(ctx))
    transitive_sources = _go_collect(_go_all_deps(ctx), "transitive_sources", sources)
    data = _go_runtime_data(ctx)
    importpath = _go_attr(ctx, "importpath", "") or _go_attr(ctx, "package_name", "")
    provider = {
        "go_package": True,
        "label_id": ctx["label"]["id"],
        "target_kind": kind,
        "importpath": importpath,
        "importmap": _go_attr(ctx, "importmap", "") or importpath,
        "package": _go_package_arg(ctx, _go_module_context(ctx)),
        "archive": output if kind == "go_library" else "",
        "binary": output if kind in ["go_binary", "go_test"] else "",
        "sources": sources,
        "transitive_sources": transitive_sources,
        "data": _go_data_inputs(ctx),
        "transitive_data": data,
        "affected_inputs": _unique(source_inputs + data + native["data"]),
        "cgo": _go_cgo_enabled(ctx),
        "default_output": output,
    }
    if kind == "go_binary":
        provider.update(_struo_executable_fields(
            output,
            runtime_files = data,
            os = _struo_normalize_os(_go_target_os(ctx)),
            architecture = _struo_normalize_architecture(_go_target_arch(ctx)),
            linkage = "dynamic" if _go_cgo_enabled(ctx) or _go_attr(ctx, "link_style", "static") == "shared" else "static",
        ))
    return provider

def _go_source_impl(ctx):
    module = _go_module_context(ctx)
    sources = _unique(_go_source_inputs(ctx) + _go_embed_inputs(ctx))
    provider = _go_base_provider(ctx, "go_source", "", sources, _go_native_info(ctx))
    provider["package"] = _go_package_arg(ctx, module)
    return provider

def _go_library_impl(ctx):
    output, _, inputs, native, _, _ = _go_declared_build(ctx, "archive", explicit_mode = False)
    return _go_base_provider(ctx, "go_library", output, inputs, native)

def _go_host_env(names):
    out = {}
    for name in names:
        value = host_env(name)
        if value:
            out[name] = value
    return out

def _go_runtime_env(ctx, run_dir):
    env = {"HOME": execution_path(run_dir + "/home")}
    for key, value in _go_host_env(_go_attr(ctx, "env_inherit", [])).items():
        env[key] = value
    for key, value in _go_attr(ctx, "env", {}).items():
        env[key] = value
    for key, value in _go_attr(ctx, "run_env", {}).items():
        env[key] = value
    return env

def _go_native_provider_fields(ctx, provider, mode, output, header, native):
    is_static = mode == "c-archive"
    is_dynamic = mode == "c-shared"
    if not is_static and not is_dynamic:
        return provider
    static_libraries = [output] if is_static else []
    dynamic_libraries = [output] if is_dynamic else []
    linkopts = list(native["linkopts"])
    if _go_target_os(ctx) not in ["darwin", "windows"]:
        linkopts.append("-pthread")
    provider.update({
        "c_provider": True,
        "headers": [header] if header else [],
        "include_dirs": [_parent_dir(header)] if header else [],
        "static_libraries": static_libraries,
        "dynamic_libraries": dynamic_libraries,
        "transitive_headers": _unique(([header] if header else []) + native["headers"]),
        "transitive_include_dirs": _unique(([_parent_dir(header)] if header else []) + native["include_dirs"]),
        "transitive_quote_include_dirs": native["quote_include_dirs"],
        "transitive_system_include_dirs": native["system_include_dirs"],
        "transitive_framework_include_dirs": native["framework_include_dirs"],
        "transitive_defines": native["defines"],
        "transitive_static_libraries": _unique(static_libraries + native["static_libraries"]),
        "transitive_dynamic_libraries": _unique(dynamic_libraries + native["dynamic_libraries"]),
        "transitive_linkopts": linkopts,
        "transitive_archives": _unique(static_libraries + native["static_libraries"]),
        "archive": output if is_static else "",
        "dylib": output if is_dynamic else "",
    })
    abi = _go_attr(ctx, "android_abi", "")
    if not abi and _go_target_os(ctx) == "android":
        abi = {
            "arm64": "arm64-v8a",
            "arm": "armeabi-v7a",
            "386": "x86",
            "amd64": "x86_64",
        }.get(_go_target_arch(ctx)) or ""
    android_libraries = [{"abi": abi, "path": output}] if is_dynamic and abi else []
    provider["android_native_libraries"] = android_libraries
    provider["transitive_android_native_libraries"] = android_libraries
    return provider

def _go_binary_impl(ctx):
    mode = _go_build_mode(ctx, "exe")
    if _go_attr(ctx, "generate_exported_header", False) and mode not in ["c-archive", "c-shared"]:
        fail(ctx["label"]["id"] + ": generate_exported_header requires c-archive or c-shared build mode")
    output, header, inputs, native, toolchain, _ = _go_declared_build(ctx, mode)
    provider = _go_base_provider(ctx, "go_binary", output, inputs, native)
    provider = _go_native_provider_fields(ctx, provider, mode, output, header, native)
    if ctx["verb"] != "run":
        return provider
    if mode not in ["exe", "pie"]:
        fail(ctx["label"]["id"] + ": only executable and position-independent executable build modes can run")
    run_dir = ctx["build_dir"] + "/run"
    log = run_dir + "/stdout.log"
    marker = run_dir + "/run.json"
    prepare_path(run_dir, kind = "directory", identifier = _go_action_identifier(ctx, "run-prepare"))
    run_action(
        display_name = "Run Go executable · " + ctx["label"]["name"],
        source_files = _action_source_files(_unique([output] + _go_runtime_data(ctx) + native["dynamic_libraries"])),
        argv = [output] + _go_attr(ctx, "args", []),
        inputs = _unique([output] + _go_runtime_data(ctx) + native["dynamic_libraries"]),
        outputs = [run_dir, log],
        stdout = log,
        stderr = log,
        env = _go_runtime_env(ctx, run_dir),
        cacheable = False,
        toolchain_identity = toolchain["identity"] + "\x00struo.go.run.v1",
        identifier = _go_action_identifier(ctx, "run"),
    )
    write_path(marker, _run_result_json(ctx["label"]["id"]))
    return provider

def _go_test_runner_source():
    return r'''package main

import (
	"bufio"
	"bytes"
	"encoding/json"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"math"
	"runtime"
	"strconv"
	"sort"
	"strings"
	"unicode/utf8"
)

const failureMessageLimit = 4000

type event struct {
	Action string `json:"Action"`
	Test string `json:"Test"`
	Output string `json:"Output"`
	Elapsed *float64 `json:"Elapsed"`
}

type failure struct {
	Message string `json:"message"`
}

type attempt struct {
	Status string `json:"status"`
	DurationMs *int64 `json:"duration_ms,omitempty"`
	Failure *failure `json:"failure,omitempty"`
}

type caseDetails struct {
	durations map[string]int64
	outputs map[string]*strings.Builder
}

type testCase struct {
	ID string `json:"id"`
	Name string `json:"name"`
	Suite string `json:"suite"`
	Status string `json:"status"`
	Attempts []attempt `json:"attempts"`
	RunnerMetadata map[string]string `json:"runner_metadata"`
}

type summary struct {
	Total int `json:"total"`
	Passed int `json:"passed"`
	Failed int `json:"failed"`
	Skipped int `json:"skipped"`
	Flaky int `json:"flaky"`
}

type report struct {
	Schema string `json:"schema"`
	Target string `json:"target"`
	Runner map[string]any `json:"runner"`
	Status string `json:"status"`
	Summary summary `json:"summary"`
	Cases []testCase `json:"cases"`
	Artifacts map[string][]string `json:"artifacts"`
	Coverage map[string]any `json:"coverage,omitempty"`
	CoverageEvidence map[string]any `json:"coverage_evidence,omitempty"`
}

func main() {
	if len(os.Args) == 2 && os.Args[1] == "--struo-trace-probe" { return }
	os.Exit(run())
}

func run() int {
	if len(os.Args) < 9 {
		fmt.Fprintln(os.Stderr, "usage: struo-go-test-runner <go> <package> <binary> <results> <log> <native-results> <coverage> <target> [--struo-rundir dir] [--struo-filter name]... -- [args...]")
		return 2
	}
	if os.Getenv("STRUO_GO_SHORT_TEST_TMP") == "1" {
		// Unix socket paths have a much smaller limit than ordinary paths.
		tmp, err := os.MkdirTemp("/tmp", "struo-go-")
		if err != nil { fmt.Fprintln(os.Stderr, err); return 2 }
		defer os.RemoveAll(tmp)
		// Keep the files in action scratch, on the workspace filesystem.
		// A killed runner can leave the alias, but not the test's files in /tmp.
		scratch := os.TempDir()
		if err := os.MkdirAll(scratch, 0o700); err != nil { fmt.Fprintln(os.Stderr, err); return 2 }
		alias := filepath.Join(tmp, "t")
		if err := os.Symlink(scratch, alias); err != nil { fmt.Fprintln(os.Stderr, err); return 2 }
		os.Setenv("TMPDIR", alias)
		os.Unsetenv("STRUO_GO_SHORT_TEST_TMP")
	}
	goTool, packagePath, binary := os.Args[1], os.Args[2], os.Args[3]
	results, logPath, nativePath := os.Args[4], os.Args[5], os.Args[6]
	coverage, target := os.Args[7], os.Args[8]
	filters, runDir, testArgs := parseArgs(os.Args[9:])
	isolateCoverage := coverage != "" && os.Getenv("STRUO_GO_COVERAGE_PER_TEST") == "1"
	for _, name := range filters {
		if strings.HasPrefix(name, "Benchmark") { isolateCoverage = false }
	}
	for _, arg := range testArgs {
		flag := strings.TrimLeft(arg, "-")
		if flag == "test.bench" || strings.HasPrefix(flag, "test.bench=") { isolateCoverage = false }
	}
	for _, path := range []string{results, logPath, nativePath, coverage} {
		if path != "" {
			if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
				fmt.Fprintln(os.Stderr, err)
				return 2
			}
		}
	}
	// An input sandbox lays out only the action's inputs, so the package
	// directory the test runs in exists only when some data file lives there.
	if runDir != "" {
		if err := os.MkdirAll(runDir, 0o755); err != nil {
			fmt.Fprintln(os.Stderr, err)
			return 2
		}
	}
	absBinary, _ := filepath.Abs(binary)
	listed, listingErr := listTests(absBinary, runDir)
	if listingErr != nil && (os.Getenv("STRUO_GO_DISCOVER") == "1" || isolateCoverage) {
		fmt.Fprintln(os.Stderr, "native test listing failed:", listingErr)
		return 2
	}
	if os.Getenv("STRUO_GO_DISCOVER") == "1" {
		units := []string{}
		for _, name := range listed { units = append(units, target+"::"+name) }
		data, err := json.Marshal(map[string]any{"schema": "struo.test_inventory.v1", "target": target, "units": units})
		if err != nil { panic(err) }
		if err := os.WriteFile(results, data, 0o644); err != nil { panic(err) }
		return 0
	}
	if isolateCoverage {
		return runIsolated(goTool, packagePath, absBinary, results, logPath, nativePath, coverage, target, listed, filters, runDir, testArgs)
	}
	available := map[string]bool{}
	for _, name := range listed {
		available[name] = true
	}
	runArgs := append([]string{}, testArgs...)
	runArgs = append(runArgs, "-test.v=test2json")
	if coverage != "" {
		absCoverage, _ := filepath.Abs(coverage)
		runArgs = append(runArgs, "-test.coverprofile="+absCoverage)
	}
	if len(filters) > 0 {
		tests, benchmarks := splitFilters(filters)
		if len(tests) > 0 {
			runArgs = append(runArgs, "-test.run="+exactPattern(tests))
		} else {
			runArgs = append(runArgs, "-test.run=^$")
		}
		if len(benchmarks) > 0 {
			runArgs = append(runArgs, "-test.bench="+exactPattern(benchmarks))
		}
	}
	native, runErr, traced := tracedTest(goTool, packagePath, absBinary, runDir, os.Getenv("STRUO_GO_COVERAGE_TRACE"), runArgs)
	if !traced {
		commandArgs := append([]string{"tool", "test2json", "-p", packagePath, absBinary}, runArgs...)
		command := exec.Command(goTool, commandArgs...)
		if runDir != "" { command.Dir = runDir }
		native, runErr = command.CombinedOutput()
	}
	statuses, details, humanLog, packageFailed := parseEvents(native)
	if len(filters) == 0 {
		for _, name := range listed {
			if _, ok := statuses[name]; !ok && runErr == nil && !packageFailed {
				if strings.HasPrefix(name, "Benchmark") {
					statuses[name] = "skipped"
				} else {
					statuses[name] = "passed"
				}
			}
		}
	} else {
		for _, name := range filters {
			if !available[name] {
				continue
			}
			if _, ok := statuses[name]; !ok && runErr == nil && !packageFailed {
				statuses[name] = "passed"
			}
		}
	}
	if err := os.WriteFile(logPath, []byte(humanLog), 0o644); err != nil {
		fmt.Fprintln(os.Stderr, err)
		return 2
	}
	if err := os.WriteFile(nativePath, native, 0o644); err != nil {
		fmt.Fprintln(os.Stderr, err)
		return 2
	}
	record := buildReport(target, packagePath, statuses, details, runErr == nil && !packageFailed, logPath, nativePath, coverage)
	encoded, _ := json.Marshal(record)
	encoded = append(encoded, '\n')
	if err := os.WriteFile(results, encoded, 0o644); err != nil {
		fmt.Fprintln(os.Stderr, err)
		return 2
	}
	if runErr != nil || packageFailed {
		return 1
	}
	return 0
}

func tracedTest(goTool, packagePath, binary, runDir, traceOutput string, runArgs []string) ([]byte, error, bool) {
	if traceOutput == "" || runtime.GOOS != "linux" { return nil, nil, false }
	trace, err := exec.LookPath("strace")
	if err != nil { return nil, nil, false }
	executable, err := os.Executable()
	if err != nil { return nil, nil, false }
	flags := []string{"-I", "1", "-f", "-e", "trace=process", "-e", "raw=execve,execveat", "-o"}
	probe := exec.Command(trace, append(append([]string{}, flags...), os.DevNull, executable, "--struo-trace-probe")...)
	probe.Dir = runDir
	if probe.Run() != nil { return nil, nil, false }
	file, err := os.Create(traceOutput)
	if err != nil { return nil, nil, false }
	defer file.Close()
	reader, writer, err := os.Pipe()
	if err != nil { return nil, nil, false }
	defer reader.Close()
	args := append(append([]string{}, flags...), "/dev/fd/3", binary)
	command := exec.Command(trace, append(args, runArgs...)...)
	command.Dir = runDir
	command.ExtraFiles = []*os.File{writer}
	var output bytes.Buffer
	command.Stdout, command.Stderr = &output, &output
	if err := command.Start(); err != nil { writer.Close(); return nil, nil, false }
	writer.Close()
	scanner := bufio.NewScanner(reader)
	primary, exitCode, written, complete := "", -1, 0, true
	for scanner.Scan() {
		line := scanner.Text()
		written += len(line) + 1
		if written <= 16 * 1024 * 1024 {
			if _, err := fmt.Fprintln(file, line); err != nil { complete = false }
		} else { complete = false }
		fields := strings.Fields(line)
		if len(fields) < 2 { continue }
		if primary == "" && (strings.Contains(line, "execve(") || strings.Contains(line, "execveat(")) { primary = fields[0] }
		if fields[0] != primary { continue }
		if len(fields) == 6 && fields[1] == "+++" && fields[2] == "exited" && fields[3] == "with" {
			value, err := strconv.Atoi(fields[4])
			if err != nil { complete = false } else { exitCode = value }
		} else if strings.Contains(line, "+++ killed by ") {
			exitCode = 1
		} else { continue }
		command.Process.Signal(os.Interrupt)
		break
	}
	if scanner.Err() != nil { complete = false }
	reader.Close()
	runErr := command.Wait()
	if !complete { os.Remove(traceOutput) }
	if exitCode == 0 { runErr = nil } else if exitCode > 0 { runErr = fmt.Errorf("native test exited with %d", exitCode) }
	converter := exec.Command(goTool, "tool", "test2json", "-p", packagePath)
	converter.Stdin = bytes.NewReader(output.Bytes())
	native, convertErr := converter.CombinedOutput()
	if runErr == nil { runErr = convertErr }
	return native, runErr, true
}

func runIsolated(goTool, packagePath, binary, results, logPath, nativePath, coverage, target string, listed, filters []string, runDir string, testArgs []string) int {
	names := filters
	if len(names) == 0 {
		names = listed
	}
	executable, err := os.Executable()
	if err != nil { panic(err) }
	combined := report{Schema: "struo.test_results.v1", Target: target,
		Runner: map[string]any{"type": "go_test", "metadata": map[string]any{"package": packagePath}},
		Status: "passed", Cases: []testCase{},
		Artifacts: map[string][]string{"logs": {}, "native_results": {}, "coverage": {}}}
	paths := []string{}
	indices := map[string]int{}
	scopes := []map[string]any{}
	allFiles := map[string]map[int]int64{}
	blocks := map[string]int64{}
	mode := ""
	log, err := os.Create(logPath)
	if err != nil { panic(err) }
	defer log.Close()
	native, err := os.Create(nativePath)
	if err != nil { panic(err) }
	defer native.Close()
	complete := len(names) > 0
	for index, name := range names {
		if strings.HasPrefix(name, "Benchmark") { complete = false; continue }
		directory := filepath.Join(filepath.Dir(results), fmt.Sprintf("coverage-case-%d", index))
		childResults, childLog := filepath.Join(directory, "results.json"), filepath.Join(directory, "test.log")
		childNative, childCoverage := filepath.Join(directory, "native.jsonl"), filepath.Join(directory, "coverage.out")
		if err := os.Remove(childCoverage); err != nil && !os.IsNotExist(err) {
			complete = false
			combined.Status = "failed"
			continue
		}
		processTrace, _ := filepath.Abs(filepath.Join(directory, "processes"))
		if err := os.Remove(processTrace); err != nil && !os.IsNotExist(err) {
			complete = false
			combined.Status = "failed"
			continue
		}
		args := []string{goTool, packagePath, binary, childResults, childLog, childNative, childCoverage, target, "--struo-filter", name}
		if runDir != "" { args = append(args, "--struo-rundir", runDir) }
		args = append(append(args, "--"), testArgs...)
		command := exec.Command(executable, args...)
		command.Env = append(os.Environ(), "STRUO_GO_COVERAGE_PER_TEST=0", "STRUO_GO_COVERAGE_TRACE="+processTrace)
		command.Stdout, command.Stderr = os.Stdout, os.Stderr
		runErr := command.Run()
		if !singleTestProcess(processTrace) { complete = false }
		var child report
		data, readErr := os.ReadFile(childResults)
		if readErr != nil || json.Unmarshal(data, &child) != nil {
			complete = false
			combined.Status = "failed"
			continue
		}
		combined.Cases = append(combined.Cases, child.Cases...)
		for key, values := range child.Artifacts { combined.Artifacts[key] = append(combined.Artifacts[key], values...) }
		for _, entry := range []struct{path string; output io.Writer}{{childLog, log}, {childNative, native}} {
			file, err := os.Open(entry.path)
			if err == nil { _, err = io.Copy(entry.output, file); file.Close() }
			if err != nil { complete = false }
		}
		profile, err := os.Open(childCoverage)
		if err == nil {
			scanner := bufio.NewScanner(profile)
			if scanner.Scan() { mode = scanner.Text() }
			for scanner.Scan() {
				fields := strings.Fields(scanner.Text())
				if len(fields) != 3 { complete = false; continue }
				count, err := strconv.ParseInt(fields[2], 10, 64)
				if err != nil { complete = false; continue }
				blocks[fields[0]+" "+fields[1]] += count
			}
			if scanner.Err() != nil { complete = false }
			profile.Close()
		} else { complete = false }
		if runErr != nil || child.Status != "passed" { combined.Status = "failed"; complete = false; continue }
		if len(child.Cases) != 1 || child.Cases[0].ID != target+"::"+name || child.Cases[0].Status != "passed" {
			complete = false
			continue
		}
		events, err := os.ReadFile(childNative)
		if err != nil { complete = false; continue }
		observed, _, _, _ := parseEvents(events)
		if observed[name] != "passed" { complete = false; continue }
		files, err := readCoverage(childCoverage, os.Getenv("STRUO_GO_MODULE_ROOT"))
		if err != nil || len(files) == 0 { complete = false; continue }
		fileIndices := []int{}
		coveredPaths := make([]string, 0, len(files))
		for path := range files { coveredPaths = append(coveredPaths, path) }
		sort.Strings(coveredPaths)
		for _, path := range coveredPaths {
			lines := files[path]
			if allFiles[path] == nil { allFiles[path] = map[int]int64{} }
			covered := false
			for line, count := range lines {
				allFiles[path][line] += count
				covered = covered || count > 0
			}
			if !covered { continue }
			position, ok := indices[path]
			if !ok { position = len(paths); indices[path] = position; paths = append(paths, path) }
			fileIndices = append(fileIndices, position)
		}
		scopes = append(scopes, map[string]any{"kind": "test", "module": target, "suite": "", "name": target+"::"+name, "files": fileIndices})
	}
	for _, c := range combined.Cases {
		combined.Summary.Total++
		switch c.Status { case "passed": combined.Summary.Passed++; case "failed": combined.Summary.Failed++; case "skipped": combined.Summary.Skipped++ }
	}
	files := []map[string]any{}
	filePaths := make([]string, 0, len(allFiles))
	for path := range allFiles { filePaths = append(filePaths, path) }
	sort.Strings(filePaths)
	for _, path := range filePaths {
		lineNumbers := []int{}
		for line := range allFiles[path] { lineNumbers = append(lineNumbers, line) }
		sort.Ints(lineNumbers)
		counts, covered := []int64{}, 0
		for _, line := range lineNumbers {
			count := allFiles[path][line]; counts = append(counts, count)
			if count > 0 { covered++ }
		}
		files = append(files, map[string]any{"path": path, "targets": []string{target}, "covered_lines": covered, "executable_lines": len(lineNumbers), "line_numbers": lineNumbers, "execution_counts": counts, "functions": []any{}})
	}
	combined.Coverage = map[string]any{"tool": "go-cover", "tool_version": runtime.Version(), "platform": runtime.GOOS+"/"+runtime.GOARCH, "partial": !complete || len(filters) > 0, "files": files}
	status := "collected"
	if !complete { status = "failed"; scopes = []map[string]any{} }
	combined.CoverageEvidence = map[string]any{"paths": paths, "scopes": scopes, "status": status}
	profile, err := os.Create(coverage)
	if err != nil { panic(err) }
	fmt.Fprintln(profile, mode)
	blockNames := make([]string, 0, len(blocks))
	for block := range blocks { blockNames = append(blockNames, block) }
	sort.Strings(blockNames)
	for _, block := range blockNames {
		count := blocks[block]
		if mode == "mode: set" && count > 0 { count = 1 }
		fmt.Fprintf(profile, "%s %d\n", block, count)
	}
	if err := profile.Close(); err != nil { panic(err) }
	encoded, err := json.Marshal(combined)
	if err != nil { panic(err) }
	if err := os.WriteFile(results, encoded, 0o644); err != nil { panic(err) }
	if combined.Status != "passed" { return 1 }
	return 0
}

func singleTestProcess(path string) bool {
	file, err := os.Open(path)
	if err != nil { return false }
	defer file.Close()
	info, err := file.Stat()
	if err != nil || info.Size() > 16 * 1024 * 1024 { return false }
	scanner := bufio.NewScanner(file)
	executions, exited := 0, false
	for scanner.Scan() {
		line := scanner.Text()
		if strings.Contains(line, "execve(") || strings.Contains(line, "execveat(") { executions++ }
		if strings.Contains(line, "fork(") || strings.Contains(line, "vfork(") { return false }
		if (strings.Contains(line, "clone(") || strings.Contains(line, "clone3(")) && !strings.Contains(line, "CLONE_THREAD") { return false }
		if strings.Contains(line, "+++ exited with 0 +++") { exited = true }
	}
	return scanner.Err() == nil && executions == 1 && exited
}

func readCoverage(path, moduleRoot string) (map[string]map[int]int64, error) {
	manifest, err := os.ReadFile(filepath.Join(moduleRoot, "go.mod"))
	if err != nil { return nil, err }
	modulePath := ""
	for _, line := range strings.Split(string(manifest), "\n") {
		fields := strings.Fields(line)
		if len(fields) >= 2 && fields[0] == "module" { modulePath = strings.Trim(fields[1], string(rune(34))); break }
	}
	if modulePath == "" { return nil, fmt.Errorf("missing module path") }
	file, err := os.Open(path)
	if err != nil { return nil, err }
	defer file.Close()
	scanner := bufio.NewScanner(file)
	if !scanner.Scan() || !strings.HasPrefix(scanner.Text(), "mode: ") { return nil, fmt.Errorf("missing coverage mode") }
	files := map[string]map[int]int64{}
	for scanner.Scan() {
		fields := strings.Fields(scanner.Text())
		if len(fields) != 3 { return nil, fmt.Errorf("invalid coverage block") }
		colon := strings.LastIndex(fields[0], ":")
		if colon < 0 { return nil, fmt.Errorf("invalid coverage location") }
		source := fields[0][:colon]
		if !strings.HasPrefix(source, modulePath+"/") { return nil, fmt.Errorf("coverage outside local module") }
		relative := strings.TrimPrefix(source, modulePath+"/")
		clean := filepath.Clean(relative)
		if filepath.IsAbs(clean) || clean == ".." || strings.HasPrefix(clean, ".."+string(filepath.Separator)) { return nil, fmt.Errorf("unsafe coverage path") }
		source = filepath.ToSlash(filepath.Join(moduleRoot, clean))
		if _, err := os.Stat(source); err != nil { return nil, err }
		bounds := strings.Split(fields[0][colon+1:], ",")
		if len(bounds) != 2 { return nil, fmt.Errorf("invalid coverage range") }
		start, e1 := strconv.Atoi(strings.Split(bounds[0], ".")[0])
		end, e2 := strconv.Atoi(strings.Split(bounds[1], ".")[0])
		count, e3 := strconv.ParseInt(fields[2], 10, 64)
		if e1 != nil || e2 != nil || e3 != nil || start < 1 || end < start || count < 0 { return nil, fmt.Errorf("invalid coverage counters") }
		if files[source] == nil { files[source] = map[int]int64{} }
		for line := start; line <= end; line++ { if count > files[source][line] { files[source][line] = count } else if _, ok := files[source][line]; !ok { files[source][line] = 0 } }
	}
	return files, scanner.Err()
}

func parseArgs(args []string) ([]string, string, []string) {
	filters := []string{}
	runDir := ""
	for index := 0; index < len(args); index++ {
		if args[index] == "--" {
			return filters, runDir, args[index+1:]
		}
		if args[index] == "--struo-filter" && index+1 < len(args) {
			filters = append(filters, args[index+1])
			index++
			continue
		}
		if args[index] == "--struo-rundir" && index+1 < len(args) {
			runDir = args[index+1]
			index++
		}
	}
	return filters, runDir, nil
}

func listTests(binary, runDir string) ([]string, error) {
	command := exec.Command(binary, "-test.list=.")
	if runDir != "" {
		command.Dir = runDir
	}
	output, err := command.Output()
	lines := strings.Split(string(output), "\n")
	out := []string{}
	for _, line := range lines {
		line = strings.TrimSpace(line)
		if strings.HasPrefix(line, "Test") || strings.HasPrefix(line, "Benchmark") || strings.HasPrefix(line, "Example") || strings.HasPrefix(line, "Fuzz") {
			out = append(out, line)
		}
	}
	return out, err
}

func splitFilters(filters []string) ([]string, []string) {
	tests, benchmarks := []string{}, []string{}
	for _, name := range filters {
		if strings.HasPrefix(name, "Benchmark") {
			benchmarks = append(benchmarks, name)
		} else {
			tests = append(tests, name)
		}
	}
	return tests, benchmarks
}

func exactPattern(names []string) string {
	patterns := make([]string, 0, len(names))
	for _, name := range names {
		parts := strings.Split(name, "/")
		for index, part := range parts {
			parts[index] = regexp.QuoteMeta(part)
		}
		patterns = append(patterns, "^"+strings.Join(parts, "$/^")+"$")
	}
	return strings.Join(patterns, "|")
}

func parseEvents(native []byte) (map[string]string, caseDetails, string, bool) {
	statuses := map[string]string{}
	details := caseDetails{durations: map[string]int64{}, outputs: map[string]*strings.Builder{}}
	log := strings.Builder{}
	packageFailed := false
	scanner := bufio.NewScanner(strings.NewReader(string(native)))
	buffer := make([]byte, 0, 64*1024)
	scanner.Buffer(buffer, 16*1024*1024)
	for scanner.Scan() {
		var value event
		if json.Unmarshal(scanner.Bytes(), &value) != nil {
			continue
		}
		log.WriteString(value.Output)
		if value.Test != "" {
			switch value.Action {
			case "output":
				details.appendOutput(value.Test, value.Output)
			case "pass":
				statuses[value.Test] = "passed"
				details.recordElapsed(value.Test, value.Elapsed)
				delete(details.outputs, value.Test)
			case "fail":
				statuses[value.Test] = "failed"
				details.recordElapsed(value.Test, value.Elapsed)
			case "skip":
				statuses[value.Test] = "skipped"
				delete(details.outputs, value.Test)
			}
		} else if value.Action == "fail" {
			packageFailed = true
		}
	}
	return statuses, details, log.String(), packageFailed
}

func (details caseDetails) recordElapsed(name string, elapsed *float64) {
	if elapsed == nil || math.IsNaN(*elapsed) || math.IsInf(*elapsed, 0) || *elapsed < 0 {
		return
	}
	details.durations[name] = int64(math.Round(*elapsed * 1000))
}

func (details caseDetails) appendOutput(name, output string) {
	for _, frame := range []string{"=== RUN ", "=== PAUSE ", "=== CONT ", "=== NAME "} {
		if strings.HasPrefix(output, frame) {
			return
		}
	}
	builder, ok := details.outputs[name]
	if !ok {
		builder = &strings.Builder{}
		details.outputs[name] = builder
	}
	if builder.Len() < 4*failureMessageLimit {
		builder.WriteString(output)
	}
}

func (details caseDetails) attempt(name, status string) attempt {
	value := attempt{Status: status}
	if status == "passed" || status == "failed" {
		if duration, ok := details.durations[name]; ok {
			value.DurationMs = &duration
		}
	}
	if status == "failed" {
		if builder, ok := details.outputs[name]; ok {
			message := strings.TrimRight(builder.String(), " \t\r\n")
			if utf8.RuneCountInString(message) > failureMessageLimit {
				message = string([]rune(message)[:failureMessageLimit])
			}
			if message != "" {
				value.Failure = &failure{Message: message}
			}
		}
	}
	return value
}

func buildReport(target, packagePath string, statuses map[string]string, details caseDetails, passedRun bool, logPath, nativePath, coveragePath string) report {
	names := make([]string, 0, len(statuses))
	for name := range statuses {
		names = append(names, name)
	}
	sort.Strings(names)
	cases := make([]testCase, 0, len(names))
	summaryValue := summary{}
	for _, name := range names {
		status := statuses[name]
		switch status {
		case "passed":
			summaryValue.Passed++
		case "failed":
			summaryValue.Failed++
		case "skipped":
			summaryValue.Skipped++
		}
		cases = append(cases, testCase{
			ID: target + "::" + name,
			Name: name,
			Suite: packagePath,
			Status: status,
			Attempts: []attempt{details.attempt(name, status)},
			RunnerMetadata: map[string]string{"package": packagePath},
		})
	}
	summaryValue.Total = len(cases)
	if !passedRun && summaryValue.Total == 0 {
		summaryValue.Total = 1
		summaryValue.Failed = 1
	}
	status := "passed"
	if !passedRun {
		status = "failed"
	}
	artifacts := map[string][]string{"logs": {logPath}, "native_results": {nativePath}}
	if coveragePath != "" {
		artifacts["coverage"] = []string{coveragePath}
	}
	return report{
		Schema: "struo.test_results.v1",
		Target: target,
		Runner: map[string]any{"type": "go_test", "metadata": map[string]any{"package": packagePath}},
		Status: status,
		Summary: summaryValue,
		Cases: cases,
		Artifacts: artifacts,
	}
}
'''

def _go_test_filter_args(ctx):
    out = []
    for value in (ctx.get("test") or {}).get("filters") or []:
        out.extend(["--struo-filter", _test_unit_suffix(ctx, value)])
    return out

def _go_test_runtime_args(ctx):
    args = []
    if _go_attr(ctx, "fail_fast", False):
        args.append("-test.failfast")
    if _go_attr(ctx, "short", False):
        args.append("-test.short")
    count = _go_attr(ctx, "count", 0)
    if count > 0:
        args.append("-test.count=" + str(count))
    parallel = _go_attr(ctx, "parallel", 0)
    if parallel > 0:
        args.append("-test.parallel=" + str(parallel))
    shuffle = _go_attr(ctx, "shuffle", "")
    if shuffle:
        args.append("-test.shuffle=" + shuffle)
    args.extend(_go_attr(ctx, "args", []))
    return args

def _go_test_env(ctx, module, scratch, test_dir):
    env = _go_action_env(ctx, module, scratch)
    env["GOWORK"] = "off"
    overrides = _go_host_env(_go_attr(ctx, "env_inherit", []))
    overrides.update(_go_attr(ctx, "test_env", {}))
    env.update(overrides)
    if host_os() in ["linux", "macos", "darwin"] and "TMPDIR" not in overrides:
        env["STRUO_GO_SHORT_TEST_TMP"] = "1"
    env["HOME"] = execution_path(test_dir + "/home")
    if "PATH" not in env and _go_system_dirs():
        # Tests that start `sh` or another system program find it, as under
        # `go test`, without the action depending on the host's own PATH.
        env["PATH"] = ":".join(_go_system_dirs())
    if _go_attr(ctx, "coverage_per_test", False):
        env["STRUO_GO_COVERAGE_PER_TEST"] = "1"
        env["STRUO_GO_MODULE_ROOT"] = module["root"] or "."
    return env

def _go_test_run_dir(ctx, module):
    rundir = _go_attr(ctx, "rundir", "")
    if rundir:
        return _go_resolution_local("", _package_relative(ctx, rundir))
    package = _go_package_arg(ctx, module)
    directory = _go_join(module["root"], package[2:]) if package.startswith("./") or package == "." else ""
    return _go_resolution_local("", directory) if directory else ""

def _go_test_info(ctx, toolchain, module, binary, runner, results, log, native, coverage, test_dir):
    package = _go_package_arg(ctx, module)
    argv = [toolchain["go"], "run", runner, toolchain["go"], package, binary, results, log, native, coverage, ctx["label"]["id"]]
    rundir = _go_test_run_dir(ctx, module)
    if rundir:
        argv.extend(["--struo-rundir", rundir])
    argv.extend(_go_test_filter_args(ctx))
    argv.append("--")
    argv.extend(_go_test_runtime_args(ctx))
    return {
        "schema": "struo.test_info.v1",
        "target": ctx["label"]["id"],
        "runner": {
            "type": "go_test",
            "display_name": "Go test",
            "metadata": {"package": package},
        },
        "command": {"argv": argv, "env": _go_test_env(ctx, module, ctx["scratch_dir"] + "/go-test-runner", test_dir), "cwd": "."},
        "outputs": {
            "results": results,
            "logs": [log],
            "native_results": [native],
            "coverage": [coverage] if coverage else [],
        },
        "listing": {"supported": True, "strategy": "go_test_list"},
        "filtering": {"case_filtering": "runner_args"},
        "sharding": {"supported": False},
        "retries": {"supported": False, "default_attempts": 1},
        "execution": {
            "cacheable": not _go_attr(ctx, "coverage_per_test", False),
            "timeout_ms": _go_attr(ctx, "timeout_ms", None),
            "run_from_workspace_root": True,
        },
        "labels": _go_attr(ctx, "labels", []),
        "metadata": {"package": package},
    }

def _go_test_impl(ctx):
    module = _go_module_context(ctx)
    toolchain = _go_toolchain(ctx)
    binary = declare_output(_go_output_name(ctx, "exe") + ".test" + (".exe" if _go_target_os(ctx) == "windows" else ""))
    scratch = ctx["scratch_dir"] + "/go-test-build"
    args = [toolchain["go"], "test", "-c"] + _go_common_build_args(ctx, module)
    cover_packages = _go_attr(ctx, "cover_packages", [])
    if _go_attr(ctx, "coverage_per_test", False) and not cover_packages:
        cover_packages = ["./..."]
    if cover_packages:
        args.append("-coverpkg=" + ",".join(cover_packages))
    link_flags = _go_link_flags(ctx)
    if link_flags:
        args.append("-ldflags=" + " ".join(link_flags))
    args.extend(["-o", _go_relative_to_module(module, binary), _go_package_arg(ctx, module)])
    inputs = _go_build_inputs(ctx, module)
    native_info = _go_native_info(ctx)
    inputs.extend(native_info["headers"] + native_info["static_libraries"] + native_info["dynamic_libraries"])
    run_action(
        display_name = "Compile Go tests · " + ctx["label"]["name"],
        history = _action_history(ctx, "go", "test.compile", [_go_target_os(ctx), _go_target_arch(ctx)]),
        presentation = _action_metadata(platforms = [_action_platform("go", _go_target_os(ctx) + "/" + _go_target_arch(ctx))]),
        source_files = _action_source_files(_unique(inputs)),
        argv = args,
        inputs = _unique(inputs),
        outputs = [binary],
        clean_paths = [scratch],
        create_dirs = [_GO_SHARED_BUILD_CACHE, scratch + "/modules", scratch + "/tmp", scratch + "/home"],
        cwd = _go_cwd(module),
        env = _go_action_env(ctx, module, scratch),
        toolchain_identity = toolchain["identity"] + "\x00struo.go.test-build.v1",
        identifier = _go_action_identifier(ctx, "test-build"),
    )
    provider = _go_base_provider(ctx, "go_test", binary, inputs, native_info)
    provider["test_binary"] = binary
    test_dir = _test_output_dir(ctx)
    results = test_dir + "/test_results.json"
    log = test_dir + "/go-test.log"
    native = test_dir + "/native_results.jsonl"
    coverage_enabled = _go_attr(ctx, "coverage", False) or _go_attr(ctx, "coverage_enabled", False) or _go_attr(ctx, "coverage_per_test", False)
    coverage = test_dir + "/coverage.out" if coverage_enabled else ""
    runner = declare_output("struo_go_test_runner.go")
    write_path(runner, _go_test_runner_source())
    if _go_attr(ctx, "coverage_per_test", False):
        provider["coverage_selection"] = {
            "inputs": _unique([path for path in _go_build_inputs(ctx, module) if path.endswith("_test.go")] + _go_existing_module_inputs(module) + _go_runtime_data(ctx) + _go_embed_inputs(ctx)),
            "tool": "go-cover",
            "tool_version": toolchain["version"].split(" ")[2],
            "platform": _go_target_os(ctx) + "/" + _go_target_arch(ctx),
            "configuration": {"toolchain": toolchain["identity"], "inherited_environment": content_sha256(_json_encode(_go_host_env(_go_attr(ctx, "env_inherit", []))))},
        }
    provider["test_info"] = _go_test_info(ctx, toolchain, module, binary, runner, results, log, native, coverage, test_dir)
    inventory = test_dir + "/inventory.json"
    provider["test_inventory"] = inventory
    rundir = _go_test_run_dir(ctx, module)
    run_dirs = [rundir] if rundir else []
    if ctx["verb"] == "test-discovery":
        runner_scratch = ctx["scratch_dir"] + "/go-test-runner"
        command = _go_test_info(ctx, toolchain, module, binary, runner, inventory, log, native, "", test_dir)["command"]
        command["env"]["STRUO_GO_DISCOVER"] = "1"
        run_action(
            argv = command["argv"],
            env = command["env"],
            inputs = _unique([runner, binary] + _go_runtime_data(ctx) + native_info["dynamic_libraries"]),
            outputs = [inventory],
            clean_paths = [runner_scratch],
            create_dirs = run_dirs + [test_dir, test_dir + "/home", _GO_SHARED_BUILD_CACHE, runner_scratch + "/modules", runner_scratch + "/tmp", runner_scratch + "/home"],
            cacheable = False,
            toolchain_identity = toolchain["identity"] + "\x00struo.go.test-discovery.v1",
        )
        return provider
    if ctx["verb"] != "test":
        return provider
    if _go_target_os(ctx) != toolchain["host_os"] or _go_target_arch(ctx) != toolchain["host_arch"]:
        fail(ctx["label"]["id"] + ": Go test execution requires the host operating system and architecture")
    runner_scratch = ctx["scratch_dir"] + "/go-test-runner"
    outputs = [test_dir, results, log, native] + ([coverage] if coverage else [])
    command = provider["test_info"]["command"]
    run_action(
        display_name = "Run Go tests · " + ctx["label"]["name"],
        source_files = _action_source_files(_unique([runner, binary] + _go_runtime_data(ctx) + native_info["dynamic_libraries"])),
        argv = command["argv"],
        inputs = _unique([runner, binary] + _go_runtime_data(ctx) + native_info["dynamic_libraries"]),
        outputs = outputs,
        clean_paths = [runner_scratch],
        create_dirs = run_dirs + [_GO_SHARED_BUILD_CACHE, runner_scratch + "/modules", runner_scratch + "/tmp", runner_scratch + "/home"],
        env = command["env"],
        cacheable = not _go_attr(ctx, "coverage_per_test", False),
        toolchain_identity = toolchain["identity"] + "\x00struo.go.test-runner.v1",
        identifier = _go_action_identifier(ctx, "test"),
    )
    return provider

def _go_unquote(value):
    if len(value) >= 2 and ((value.startswith("\"") and value.endswith("\"")) or (value.startswith("`") and value.endswith("`"))):
        return value[1:len(value) - 1]
    return value

def _go_mod_tokens(raw):
    line = raw.replace("\t", " ").replace("\r", " ").strip()
    if not line or line.startswith("//"):
        return []
    comment = -1
    for index in range(len(line) - 1):
        if line[index:index + 2] == "//" and (index == 0 or line[index - 1] == " "):
            comment = index
            break
    if comment >= 0:
        line = line[:comment].strip()
    return [_go_unquote(value) for value in line.split(" ") if value]

def _go_parse_replace(tokens):
    arrow = -1
    for index in range(len(tokens)):
        if tokens[index] == "=>":
            arrow = index
            break
    if arrow < 1 or arrow + 1 >= len(tokens):
        fail("invalid replace directive in Go module manifest")
    old = tokens[:arrow]
    new = tokens[arrow + 1:]
    return {
        "path": old[0],
        "version": old[1] if len(old) > 1 else "",
        "replacement_path": new[0],
        "replacement_version": new[1] if len(new) > 1 else "",
    }

def _go_parse_manifest(content, path):
    module_path = ""
    go_version = ""
    requires = {}
    replacements = {}
    block = ""
    for raw in content.split("\n"):
        tokens = _go_mod_tokens(raw)
        if not tokens:
            continue
        if block:
            if tokens[0] == ")":
                block = ""
                continue
            directive = block
            values = tokens
        else:
            directive = tokens[0]
            values = tokens[1:]
            if values and values[0] == "(":
                block = directive
                continue
        if directive == "module" and values:
            module_path = values[0]
        elif directive == "go" and values:
            go_version = values[0]
        elif directive == "require" and len(values) >= 2:
            requires[values[0]] = values[1]
        elif directive == "replace":
            replacement = _go_parse_replace(values)
            replacements[replacement["path"] + "\x00" + replacement["version"]] = replacement
    if not module_path:
        fail(path + ": expected a module directive")
    if not go_version:
        go_version = "1.16"
    version_parts = go_version.split(".")
    if int(version_parts[0]) < 1 or (int(version_parts[0]) == 1 and int(version_parts[1]) < 17):
        fail(path + ": go_dependencies requires a Go 1.17 or newer module manifest so transitive requirements are complete")
    return {
        "module": module_path,
        "go": go_version,
        "requires": requires,
        "replacements": replacements,
    }

def _go_parse_sums(contents):
    sums = {}
    for content in contents:
        for raw in content.split("\n"):
            values = [value for value in raw.strip().split(" ") if value]
            if len(values) != 3:
                continue
            version = values[1]
            if version.endswith("/go.mod"):
                continue
            sums[values[0] + "\x00" + version] = values[2]
    return sums

def _go_vendor_modules(content, include_empty = False):
    records = {}
    order = []
    current = None
    for raw in content.split("\n"):
        line = raw.strip()
        if not line:
            continue
        if line.startswith("# ") and not line.startswith("##"):
            header = line[2:].strip()
            values = [value for value in header.split(" ") if value]
            replacement = None
            if "=>" in values:
                replacement = _go_parse_replace(values)
                left = []
                for value in values:
                    if value == "=>":
                        break
                    left.append(value)
                values = left
            path = values[0]
            version = values[1] if len(values) > 1 else ""
            key = path + "\x00" + version
            current = records.get(key)
            if current == None:
                current = {
                    "path": path,
                    "version": version,
                    "replacement_path": "",
                    "replacement_version": "",
                    "explicit": False,
                    "packages": [],
                }
                records[key] = current
                order.append(key)
            if replacement != None:
                current["replacement_path"] = replacement["replacement_path"]
                current["replacement_version"] = replacement["replacement_version"]
        elif line.startswith("## "):
            if current != None and "explicit" in line:
                current["explicit"] = True
        elif not line.startswith("#") and current != None:
            current["packages"].append(line)
    return [records[key] for key in order if include_empty or records[key]["packages"]]

def _go_resolver_file(ctx, path, description):
    key = path[2:] if path.startswith("./") else path
    value = (ctx.get("files") or {}).get(key)
    if value == None:
        fail(ctx["label"]["id"] + ": " + description + " `" + path + "` must be included in resolver_inputs, or srcs when resolver_inputs is omitted")
    return value

def _go_safe_name(value):
    out = []
    for ch in value.elems():
        code = ord(ch)
        if (code >= ord("a") and code <= ord("z")) or (code >= ord("A") and code <= ord("Z")) or (code >= ord("0") and code <= ord("9")) or ch == "-" or ch == ".":
            out.append(ch)
        elif ch == "_":
            out.append("_u")
        else:
            out.append("_x" + str(code) + "_")
    return "".join(out)

def _go_module_target_name(module):
    version = module["version"] or "local"
    return "go-module-" + _go_safe_name(module["path"] + "@" + version)

def _go_manifest_replacement(manifest, path, version):
    return manifest["replacements"].get(path + "\x00" + version) or manifest["replacements"].get(path + "\x00")

def _go_dependencies_resolver(ctx):
    if (ctx.get("attrs") or {}).get("_go_resolved"):
        # Native Go discovery already emitted this set's modules beside it.
        return {"targets": [], "roots": []}
    manifest_path = (ctx.get("attrs") or {}).get("manifest") or "go.mod"
    sum_files = (ctx.get("attrs") or {}).get("sum_files") or ["go.sum"]
    workspace_file = (ctx.get("attrs") or {}).get("workspace_file") or ""
    vendor_dir = _go_trim_slashes((ctx.get("attrs") or {}).get("vendor_dir") or "vendor")
    vendor_manifest = vendor_dir + "/modules.txt"
    manifest = None
    if not workspace_file:
        manifest = _go_parse_manifest(_go_resolver_file(ctx, manifest_path, "Go module manifest"), manifest_path)
    else:
        _go_resolver_file(ctx, workspace_file, "Go workspace file")
    sums = _go_parse_sums([_go_resolver_file(ctx, path, "Go checksum file") for path in sum_files])
    modules = _go_vendor_modules(_go_resolver_file(ctx, vendor_manifest, "Go vendor manifest"))
    targets = []
    names = []
    for module in modules:
        if manifest != None:
            required = manifest["requires"].get(module["path"])
            if required == None:
                fail(ctx["label"]["id"] + ": vendored module `" + module["path"] + "` is absent from the complete Go module requirement graph")
            if required != module["version"]:
                fail(ctx["label"]["id"] + ": vendored module `" + module["path"] + "` version `" + module["version"] + "` does not match go.mod version `" + required + "`")
            replacement = _go_manifest_replacement(manifest, module["path"], module["version"])
            if module["replacement_path"]:
                if replacement == None:
                    fail(ctx["label"]["id"] + ": vendored replacement for `" + module["path"] + "` is absent from go.mod")
                if replacement["replacement_path"] != module["replacement_path"] or replacement["replacement_version"] != module["replacement_version"]:
                    fail(ctx["label"]["id"] + ": vendored replacement for `" + module["path"] + "` does not match go.mod")
            elif replacement != None:
                fail(ctx["label"]["id"] + ": go.mod replacement for `" + module["path"] + "` is absent from vendor/modules.txt")
        checksum_path = module["replacement_path"] or module["path"]
        checksum_version = module["replacement_version"] or module["version"]
        local_replacement = module["replacement_path"].startswith(".") or module["replacement_path"].startswith("/")
        checksum = "" if local_replacement else sums.get(checksum_path + "\x00" + checksum_version)
        if checksum_version and not local_replacement and not checksum:
            fail(ctx["label"]["id"] + ": vendored module `" + checksum_path + "` version `" + checksum_version + "` has no source checksum in the declared Go checksum files")
        name = _go_module_target_name(module)
        names.append(name)
        source_root = vendor_dir + "/" + module["path"]
        targets.append({
            "name": name,
            "kind": "go_module",
            "deps": [],
            "srcs": [source_root + "/**/*"],
            "attrs": {
                "_dependency_inventory": _dependency_inventory_record(ctx, "go.v1", "go",
                    module["replacement_path"] if module["replacement_version"] else module["path"],
                    module["replacement_version"] if module["replacement_path"] else module["version"],
                    source = "vendor:" + _go_join(ctx["label"]["package"], source_root)),
                "module_path": module["path"],
                "version": module["version"],
                "checksum": checksum or "",
                "replacement_path": module["replacement_path"],
                "replacement_version": module["replacement_version"],
                "source_root": source_root,
                "packages": module["packages"],
                "_go_locked": True,
            },
        })
    return {
        "targets": targets,
        "roots": names,
        "attrs": {"_go_resolved": True, "_go_module_targets": names, "_dependency_inventory": _dependency_inventory_record(ctx, "go.v1")},
    }

def _go_host_module_cache(ctx):
    go = _go_toolchain(ctx)["go"]
    root = host_command([go, "env", "GOMODCACHE"]).strip()
    if not root:
        fail(ctx["label"]["id"] + ": `go env GOMODCACHE` is empty")
    return root

def _go_fetch_module(ctx, cached, destination):
    path = _go_attr(ctx, "replacement_path", "") or _go_attr(ctx, "module_path", "")
    version = _go_attr(ctx, "replacement_version", "") or _go_attr(ctx, "version", "")
    sums = {}
    records = list(_go_attr(ctx, "_go_checksums", []))
    for sum_path in _go_attr(ctx, "_go_sum_files", [_go_join(ctx["label"]["package"], "go.sum")]):
        if not host_file_exists(workspace_root() + "/" + sum_path):
            continue
        records.extend(host_file_read(workspace_root() + "/" + sum_path).split("\n"))
    for line in records:
        fields = line.split()
        if len(fields) == 3 and fields[2].startswith("h1:") and fields[0] == path:
            if fields[1] in sums and sums[fields[1]] != fields[2]:
                fail("conflicting Go checksums for " + path + " " + fields[1])
            sums[fields[1]] = fields[2]
    if not sums.get(version) or not sums.get(version + "/go.mod"):
        fail("missing supported Go checksum for " + path + "@" + version + "; run go mod download " + path + "@" + version)
    scratch = ctx["scratch_dir"] + "/fetch"
    manifest = scratch + "/go.mod"
    checksum_file = scratch + "/go.sum"
    write_path(manifest, "module struo.invalid/fetch\n\ngo 1.17\n")
    write_path(checksum_file, path + " " + version + " " + sums[version] + "\n" + path + " " + version + "/go.mod " + sums[version + "/go.mod"] + "\n")
    cache = scratch + "/cache"
    go = _go_toolchain(ctx)
    env = _go_download_environment(ctx, go, scratch, cache)
    cached_manifest = cache + "/cache/download/" + _go_escape_module(path) + "/@v/" + _go_escape_module(version) + ".mod"
    run_action(
        argv = [go["go"], "mod", "download", path + "@" + version],
        inputs = [manifest, checksum_file],
        outputs = [cache + "/" + cached, cached_manifest],
        clean_paths = [cache],
        create_dirs = [cache, scratch + "/home"],
        cwd = scratch,
        env = env,
        network = "unrestricted",
        toolchain_identity = go["identity"],
        identifier = _go_action_identifier(ctx, "fetch"),
    )
    copy_path(cache + "/" + cached, destination)
    metadata = declare_output("module.mod")
    copy_path(cached_manifest, metadata)
    return metadata

def _go_check_proxy_credentials(env, prefix):
    for name in ["GOPROXY", "GOSUMDB", "HTTP_PROXY", "HTTPS_PROXY", "http_proxy", "https_proxy"]:
        for url in env.get(name, "").replace("|", ",").replace(",", " ").split():
            if "@" in url.split("://")[-1].split("/")[0]:
                fail(prefix + ": credential-bearing proxy URL in " + name + " is unsupported; use a credential-free proxy until secure routing is available")

def _go_download_policy(ctx, go):
    root = workspace_root() + "/" + ctx["label"]["package"]
    env = _go_configuration_values(go["go"], ["GOPROXY", "GOPRIVATE", "GONOPROXY", "GONOSUMDB", "GOSUMDB", "GOINSECURE", "GOVCS"], cwd = root)
    env.update(_go_host_env(["PATH", "HTTP_PROXY", "HTTPS_PROXY", "NO_PROXY", "http_proxy", "https_proxy", "no_proxy", "SSL_CERT_FILE", "SSL_CERT_DIR"]))
    _go_check_proxy_credentials(env, ctx["label"]["id"])
    return env

def _go_download_environment(ctx, go, scratch, cache):
    env = dict(ctx["attr"].get("_go_download_policy") or _go_download_policy(ctx, go))
    env.update({"GOENV": "off", "GOROOT": go["goroot"], "GOTOOLCHAIN": "local", "GOWORK": "off", "GOFLAGS": "-modcacherw", "HOME": execution_path(scratch + "/home"), "GOMODCACHE": execution_path(cache)})
    return env

def _go_module_impl(ctx):
    if not _go_attr(ctx, "_go_locked", False):
        fail(ctx["label"]["id"] + ": go_module targets are generated by go_dependencies")
    cached = _go_attr(ctx, "_go_cache_module", "")
    manifest = ""
    if cached:
        destination = _go_attr(ctx, "source_root", "")
        manifest = _go_fetch_module(ctx, cached, destination)
        sources = [destination]
    elif _go_attr(ctx, "_go_source_files", []):
        sources = _go_attr(ctx, "_go_source_files", [])
    else:
        sources = glob(ctx["srcs"])
    return {
        "go_module": True,
        "label_id": ctx["label"]["id"],
        "target_kind": "go_module",
        "module_path": _go_attr(ctx, "module_path", ""),
        "version": _go_attr(ctx, "version", ""),
        "checksum": _go_attr(ctx, "checksum", ""),
        "replacement_path": _go_attr(ctx, "replacement_path", ""),
        "replacement_version": _go_attr(ctx, "replacement_version", ""),
        "source_root": _package_relative(ctx, _go_attr(ctx, "source_root", "")),
        "packages": _go_attr(ctx, "packages", []),
        "manifest": manifest,
        "sources": sources,
        "transitive_sources": sources + ([manifest] if manifest else []),
        "affected_inputs": sources,
    }

def _go_dependencies_impl(ctx):
    if not _go_attr(ctx, "_go_resolved", False):
        fail(ctx["label"]["id"] + ": go_dependencies must be expanded by its graph resolver")
    module_root = ctx["label"]["package"]
    manifest = _package_relative(ctx, _go_attr(ctx, "manifest", "go.mod"))
    sum_files = [_package_relative(ctx, path) for path in _go_attr(ctx, "sum_files", ["go.sum"])]
    vendor_dir = _package_relative(ctx, _go_attr(ctx, "vendor_dir", "vendor"))
    vendor_manifest = vendor_dir + "/modules.txt"
    workspace_file = _package_relative(ctx, _go_attr(ctx, "workspace_file", ""))
    modules = [dep for dep in ctx["deps"] if dep.get("go_module")]
    module_cache = _go_attr(ctx, "_go_module_cache", "")
    if module_cache:
        # The module graph is loaded from every go.mod it reaches, and each
        # module whose packages build is verified against its zip hash, so a
        # build needs those small metadata files but not the downloaded zips.
        vendor_dir = ""
        vendor_manifest = ""
        host_cache = _go_host_module_cache(ctx)
        metadata = []
        for path in _go_attr(ctx, "_go_cache_files", []):
            destination = module_cache + "/" + path
            materialize_host_file(host_cache + "/" + path, destination, display_name = "Snapshot Go module metadata " + path.split("/@v/")[-1])
            metadata.append(destination)
        own = [path for path in [manifest] + sum_files if host_file_exists(workspace_root() + "/" + path)] + metadata
        sources = _go_collect(modules, "transitive_sources", own)
    else:
        own = [manifest, vendor_manifest] + ([workspace_file] if workspace_file else [])
        if _go_attr(ctx, "_affected_srcs", None) != None:
            # Native discovery lists go.sum whether or not the module has one.
            own.extend([path for path in sum_files if host_file_exists(workspace_root() + "/" + path)])
        else:
            own.extend(sum_files)
        sources = _go_collect(modules, "transitive_sources", own)
    sources = _unique(sources + _go_attr(ctx, "_go_workspace_files", []))
    return {
        "go_dependency_set": True,
        "label_id": ctx["label"]["id"],
        "target_kind": "go_dependencies",
        "module_root": module_root,
        "manifest": manifest,
        "sum_files": sum_files,
        "vendor_dir": vendor_dir,
        "vendor_manifest": vendor_manifest,
        "module_cache": module_cache,
        "workspace_file": workspace_file,
        "modules": modules,
        "transitive_sources": sources,
        "affected_inputs": sources,
    }

_GO_LIST_FILE_FIELDS = ["GoFiles", "CgoFiles", "CFiles", "CXXFiles", "MFiles", "HFiles", "FFiles", "SFiles", "SwigFiles", "SwigCXXFiles", "SysoFiles"]

_GO_LIST_CGO_FLAG_FIELDS = ["CgoCFLAGS", "CgoCPPFLAGS", "CgoCXXFLAGS", "CgoFFLAGS"]

def _go_native_include_dirs(entry):
    out = []
    for field in _GO_LIST_CGO_FLAG_FIELDS:
        flags = entry.get(field) or []
        for index in range(len(flags)):
            flag = flags[index]
            for prefix in ["-I", "-iquote", "-isystem", "-idirafter"]:
                if flag == prefix and index + 1 < len(flags):
                    out.append(flags[index + 1])
                elif flag.startswith(prefix) and len(flag) > len(prefix) and not (prefix == "-I" and flag.startswith("-iquote")):
                    out.append(flag[len(prefix):])
    return _unique(out)

# Workspace-relative directories holding a struo.toml or another go.mod below
# the seed. Their files belong to those packages, so the dependency set leaves
# them out of what it claims and they fall back to their own package.
def _go_native_nested_roots(package):
    roots = {}
    prefix = package + "/" if package else ""
    found = glob(["**/go.mod", "**/struo.toml"], exclude = [".git/**", ".struo/**"])
    for path in found:
        if not path.startswith(prefix):
            continue
        parts = path[len(prefix):].split("/")
        if len(parts) < 2 or parts[-1] not in ["go.mod", "struo.toml"]:
            continue
        if [part for part in parts[:-1] if part in ["vendor", "testdata", "node_modules"] or part.startswith(".")]:
            continue
        roots["/".join(parts[:-1])] = True
    return roots

# The module-relative path a relative `literal` names from package directory
# `relative`, or None when it climbs out of the module. Segments after the
# first one holding a format verb or glob are dropped, leaving the directory.
def _go_native_resolve(relative, literal):
    parts = [] if relative == "." else relative.split("/")
    for segment in literal.split("/"):
        if "%" in segment or "*" in segment or "{" in segment or "\\" in segment:
            break
        if segment in ["", "."]:
            continue
        if segment == "..":
            if not parts:
                return None
            parts.pop()
        else:
            parts.append(segment)
    return "/".join(parts) if parts else None

# Files outside a test's package directory that its Go files reach with a
# relative path such as `"../fixtures"` or `path.Join(dir, "/../testdata")`.
def _go_native_relative_reads(files, sources, relative):
    out = []
    for source in sources:
        text = files.get(source) or ""
        if "../" not in text:
            continue
        chunks = text.split("\"")
        for index in range(1, len(chunks), 2):
            literal = chunks[index].lstrip("/")
            if not literal.startswith("../") or "\n" in literal:
                continue
            resolved = _go_native_resolve(relative, literal)
            if resolved and not (relative != "." and (resolved == relative or resolved.startswith(relative + "/"))):
                out.extend([resolved, resolved + "/**/*"])
    return _unique(out)

# Headers a cgo preamble includes by a relative path above its package
# directory, such as `#include "../shared/offset.h"`.
def _go_native_cgo_includes(files, sources, relative):
    out = []
    for source in sources:
        text = files.get(source) or ""
        if "../" not in text:
            continue
        for line in text.split("\n"):
            line = line.strip()
            if line.startswith("//"):
                line = line[2:].strip()
            if not line.startswith("#") or "include" not in line or line.count("\"") < 2:
                continue
            literal = line.split("\"")[1]
            if literal.startswith("../"):
                resolved = _go_native_resolve(relative, literal)
                if resolved:
                    out.append(resolved)
    return _unique(out)

def _go_native_load_errors(listed):
    out = []
    for entry in listed:
        error = entry.get("Error")
        if not error:
            continue
        message = error.get("Err") or ""
        if "build constraints exclude all Go files" in message or "no Go files" in message:
            continue
        position = error.get("Pos") or entry.get("ImportPath") or ""
        out.append(position + ": " + message)
    return _unique(out)

def _go_escape_module(path):
    out = []
    for ch in path.elems():
        if ch >= "A" and ch <= "Z":
            out.append("!" + ch.lower())
        else:
            out.append(ch)
    return "".join(out)

def _go_native_objects(output):
    output = output.strip()
    if not output:
        return []
    return json_decode("[" + output.replace("\n}\n{", "\n},\n{") + "]")

def _go_native_files(package, fields):
    out = []
    for field in fields:
        out.extend(package.get(field) or [])
    return out

def _go_native_relative(root, path, description):
    if path == root:
        return "."
    if not path.startswith(root + "/") or (host_path_exists(path) and not host_path_is_within(path, root)):
        _diagnostic_fail("go_path_outside_workspace", None, description + " `" + path + "` is outside the Struo workspace", "Move the Go workspace and local modules inside the Struo workspace, or use GOWORK=off to build an independent module.")
    parts = path[len(root) + 1:].split("/")
    if ".." in parts:
        _diagnostic_fail("go_path_not_normalized", None, description + " must use a normalized path", "Set GOWORK to a normalized absolute path inside the Struo workspace.")
    return "/".join([part for part in parts if part and part != "."])

def _go_native_join(directory, name):
    return name if not directory or directory == "." else directory + "/" + name

# A workspace-relative path as the seed package sees it, climbing with `../`
# when the path lies outside the package.
def _go_native_from_package(package, path):
    base = [part for part in package.split("/") if part]
    parts = [part for part in path.split("/") if part and part != "."]
    common = 0
    for index in range(min(len(base), len(parts))):
        if base[index] != parts[index]:
            break
        common = index + 1
    return "/".join([".."] * (len(base) - common) + parts[common:])

def _go_native_base_name(module_path, relative):
    if relative != ".":
        return relative.replace("/", "_")
    parts = module_path.split("/")
    last = parts[-1]
    if len(parts) > 1 and len(last) > 1 and last[0] == "v" and last[1:].isdigit():
        last = parts[-2]
    return last

def _go_workspace_resolver(ctx):
    return _go_graph_workspace_seed(ctx)

def _go_workspace_impl(ctx):
    return {
        "label_id": ctx["label"]["id"],
        "target_kind": "go_workspace",
        "go_workspace": True,
        "targets": ctx["deps"],
    }

_GO_MODULE_ATTRS = [
    attr("module_root", "string", docs = "Workspace-relative Go module root. Defaults to the package containing struo.toml.", configurable = False),
    attr("package", "string", docs = "Go package pattern built relative to module_root. Defaults to the target package.", configurable = False),
    attr("package_root", "string", docs = "Buck-compatible alias for package.", configurable = False),
    attr("go_work", "string", docs = "Workspace-relative go.work file used for the action. Defaults to GOWORK=off.", configurable = False),
    attr("mod_mode", "string", default = "\"vendor\"", docs = "Go module loading mode. vendor is the reproducible default; readonly is supported for pre-populated module caches.", configurable = False),
]

_GO_TOOLCHAIN_ATTRS = [
    attr("go", "string", docs = "Override path to the Go command.", configurable = False),
    attr("_go_toolchain", "map<string,string>", default = "{}", docs = "Resolver-owned native toolchain observations retained with generated targets.", configurable = False),
    attr("goos", "string", default = "\"auto\"", docs = "Destination Go operating system. Defaults to the host.", configurable = False),
    attr("goarch", "string", default = "\"auto\"", docs = "Destination Go architecture. Defaults to the host.", configurable = False),
    attr("cc", "string", docs = "C compiler used when cgo is enabled.", configurable = False),
    attr("cxx", "string", docs = "C++ compiler used when cgo is enabled.", configurable = False),
]

_GO_COMPILE_ATTRS = _GO_MODULE_ATTRS + _GO_TOOLCHAIN_ATTRS + [
    attr("importpath", "string", docs = "Import path exposed by this package.", configurable = False),
    attr("package_name", "string", docs = "Buck-compatible import path exposed by this package.", configurable = False),
    attr("importmap", "string", docs = "Compiler import identity. Defaults to importpath.", configurable = False),
    attr("importpath_aliases", "list<string>", default = "[]", docs = "Alternate import paths accepted while migrating Bazel targets.", configurable = False),
    attr("embedsrcs", "list<string>", default = "[]", docs = "Files consumed by //go:embed directives.", configurable = False),
    attr("embed_srcs", "list<string>", default = "[]", docs = "Buck-compatible alias for embedsrcs.", configurable = False),
    attr("headers", "list<string>", default = "[]", docs = "Buck-compatible cgo header inputs.", configurable = False),
    attr("header_namespace", "string", docs = "Buck-compatible logical namespace retained for native dependency migrations.", configurable = False),
    attr("data", "list<string>", default = "[]", docs = "Runtime data file globs propagated to binaries and tests.", configurable = False),
    attr("resources", "list<string>", default = "[]", docs = "Buck-compatible runtime resource file globs.", configurable = False),
    attr("gc_goopts", "list<string>", default = "[]", docs = "Options passed to the Go compiler for every package.", configurable = False),
    attr("compiler_flags", "list<string>", default = "[]", docs = "Buck-compatible alias for Go compiler options.", configurable = False),
    attr("assembler_flags", "list<string>", default = "[]", docs = "Options passed to the Go assembler.", configurable = False),
    attr("tags", "list<string>", default = "[]", docs = "Go build constraint tags.", configurable = True),
    attr("gotags", "list<string>", default = "[]", docs = "Bazel-compatible alias for Go build constraint tags.", configurable = True),
    attr("build_tags", "list<string>", default = "[]", docs = "Buck-compatible alias for Go build constraint tags.", configurable = True),
    attr("cgo", "bool", default = "false", docs = "Enable cgo compilation for this target.", configurable = False),
    attr("pure", "string", default = "\"auto\"", docs = "Bazel-compatible cgo policy: on disables cgo, off enables it, and auto follows cgo.", configurable = False),
    attr("copts", "list<string>", default = "[]", docs = "C compiler options used by cgo.", configurable = False),
    attr("cppopts", "list<string>", default = "[]", docs = "C preprocessor options used by cgo.", configurable = False),
    attr("cxxopts", "list<string>", default = "[]", docs = "C++ compiler options used by cgo.", configurable = False),
    attr("clinkopts", "list<string>", default = "[]", docs = "C linker options used by cgo.", configurable = False),
    attr("env", "map<string,string>", default = "{}", docs = "Environment variables passed to Go build actions.", configurable = False),
    attr("trimpath", "bool", default = "true", docs = "Remove host filesystem paths from compiled artifacts.", configurable = False),
    attr("race", "string", default = "\"auto\"", docs = "Race detector mode: auto, on, or off.", configurable = False),
    attr("msan", "string", default = "\"auto\"", docs = "Memory sanitizer mode: auto, on, or off.", configurable = False),
    attr("asan", "string", default = "\"auto\"", docs = "Address sanitizer mode: auto, on, or off.", configurable = False),
    attr("pgoprofile", "string", docs = "Package-relative profile used for profile-guided optimization.", configurable = False),
    attr("coverage", "bool", default = "false", docs = "Instrument the target for coverage.", configurable = False),
    attr("coverage_enabled", "bool", default = "false", docs = "Buck-compatible alias for coverage.", configurable = False),
    attr("coverage_mode", "string", docs = "Coverage mode: set, count, or atomic.", configurable = False),
]

_GO_LINK_ATTRS = [
    attr("out", "string", docs = "Exact output file name.", configurable = False),
    attr("basename", "string", docs = "Output base name before the platform extension.", configurable = False),
    attr("output_name", "string", docs = "Buck-compatible alias for basename.", configurable = False),
    attr("build_mode", "string", docs = "Go build mode: exe, pie, plugin, c-archive, c-shared, shared, or archive.", configurable = False),
    attr("linkmode", "string", default = "\"auto\"", docs = "Bazel-compatible build mode alias.", configurable = False),
    attr("link_style", "string", default = "\"static\"", docs = "Buck-compatible link style: static, static_pic, or shared.", configurable = False),
    attr("link_mode", "string", default = "\"auto\"", docs = "Buck-compatible Go linker mode: auto, internal, or external.", configurable = False),
    attr("gc_linkopts", "list<string>", default = "[]", docs = "Options passed to the Go linker.", configurable = False),
    attr("linker_flags", "list<string>", default = "[]", docs = "Buck-compatible Go linker options.", configurable = False),
    attr("external_linker_flags", "list<string>", default = "[]", docs = "Options passed through the Go linker to the external linker.", configurable = False),
    attr("x_defs", "map<string,string>", default = "{}", docs = "Link-time string variable definitions lowered to -X options.", configurable = False),
    attr("strip", "bool", default = "false", docs = "Strip symbol and debugging tables from the final binary.", configurable = False),
    attr("static", "string", default = "\"auto\"", docs = "Static linking policy: auto, on, or off.", configurable = False),
    attr("android_abi", "string", docs = "Android Application Binary Interface directory exposed by c-shared outputs.", configurable = False),
    attr("generate_exported_header", "bool", default = "false", docs = "Buck-compatible request for the header emitted by C archive and C shared modes.", configurable = False),
]

_GO_DEP_EDGES = [
    dep("deps", ["go_package", "go_dependency_set", "c_provider"], "Go packages, locked module sets, and native providers consumed by the target."),
    dep("embed", ["go_package"], "Go source or library providers compiled into the same package."),
    dep("cdeps", ["c_provider"], "Native dependencies consumed through cgo."),
]

_GO_SOURCE_REFERENCES = [
    source_reference(
        "Bazel rules_go",
        "go_source",
        "https://raw.githubusercontent.com/bazel-contrib/rules_go/c6b35c2367d164f27af4825422d5c70c3365f6fb/go/private/rules/source.bzl",
        "Preserve reusable source, data, dependency, and embedding roles.",
        content_digest = "74cceee5ed74660b14d3ef08bb35010bf5e6ca817fe1d0c11e50affe69dfa965",
    ),
]

_GO_LIBRARY_REFERENCES = [
    source_reference(
        "Bazel rules_go",
        "go_library",
        "https://raw.githubusercontent.com/bazel-contrib/rules_go/c6b35c2367d164f27af4825422d5c70c3365f6fb/go/private/rules/library.bzl",
        "Preserve package identity, source embedding, cgo, archive, and coverage behavior.",
        content_digest = "5ce524ff9cdea71a0a463b92295c4f124e629535406295d9e9a92f6aa1e47a46",
    ),
    source_reference(
        "Buck2",
        "go_library",
        "https://raw.githubusercontent.com/facebook/buck2/afaea83d9dfcd27d28fa5101b0e885a066a10737/prelude/go/go_library.bzl",
        "Preserve package archive, compiler flag, coverage, cgo, and native propagation roles.",
        content_digest = "c00863d71d94c5a9bbc8dcf0c499d3679a17ec05a8019a870f661e6c9ecddfe4",
    ),
]

_GO_BINARY_REFERENCES = [
    source_reference(
        "Bazel rules_go",
        "go_binary",
        "https://raw.githubusercontent.com/bazel-contrib/rules_go/c6b35c2367d164f27af4825422d5c70c3365f6fb/go/private/rules/binary.bzl",
        "Preserve executable, cross-compilation, build-mode, cgo export, and run behavior.",
        content_digest = "6159d3417e29a525ac90163ee53610a05dd1485ffd29d23b5a353aadeffd4ead",
    ),
    source_reference(
        "Bazel rules_go",
        "go_cross_binary",
        "https://raw.githubusercontent.com/bazel-contrib/rules_go/c6b35c2367d164f27af4825422d5c70c3365f6fb/go/private/rules/cross.bzl",
        "Express cross-compilation on the typed Go operating-system and architecture attributes instead of a wrapper target.",
        content_digest = "ae116d7cba68433ad3f5a9693dc1f821d3f9e2d38924ca4d416e50fbe1545d31",
    ),
    source_reference(
        "Buck2",
        "go_binary",
        "https://raw.githubusercontent.com/facebook/buck2/afaea83d9dfcd27d28fa5101b0e885a066a10737/prelude/go/go_binary.bzl",
        "Preserve compile, link, runtime resource, and distribution output roles.",
        content_digest = "3c2c2c269e45afbb4cc86f953e23ac891e21f7e3c12248acf01cd04b7875ffe2",
    ),
    source_reference(
        "Buck2",
        "go_exported_library",
        "https://raw.githubusercontent.com/facebook/buck2/afaea83d9dfcd27d28fa5101b0e885a066a10737/prelude/go/go_exported_library.bzl",
        "Expose C archive and C shared build modes through generic native providers.",
        content_digest = "f8ae2f0ff3229c99ce9cea1d075eb4977fbcd18b057ea0927a7e5662036641c7",
    ),
]

_GO_TEST_REFERENCES = [
    source_reference(
        "Bazel rules_go",
        "go_test",
        "https://raw.githubusercontent.com/bazel-contrib/rules_go/c6b35c2367d164f27af4825422d5c70c3365f6fb/go/private/rules/test.bzl",
        "Preserve internal and external test execution, filtering, coverage, and test environment behavior.",
        content_digest = "69f8e2b3c6b70b12b8012feb75cf7f0679c075c73e0623ba3d44a2b349d66c00",
    ),
    source_reference(
        "Buck2",
        "go_test",
        "https://raw.githubusercontent.com/facebook/buck2/afaea83d9dfcd27d28fa5101b0e885a066a10737/prelude/go/go_test.bzl",
        "Preserve target-under-test composition, exact runner behavior, coverage, and resource roles.",
        content_digest = "442667c0055a396eaaac9953022dee796e591fa1e2e315f41c7fb312128e461a",
    ),
]

_GO_DEPENDENCY_REFERENCES = [
    source_reference(
        "Bazel Gazelle",
        "go_deps.from_file",
        "https://raw.githubusercontent.com/bazelbuild/bazel-gazelle/a1b7ff21027be138c00498d328fcd2af698e259a/internal/bzlmod/go_mod.bzl",
        "Read native requirements and checksums without treating go.sum as a selected-version lockfile.",
        content_digest = "dc29c4b2ab5e158b5926213cac5e4297ec1cb735f9b1f3dc524696ff48610995",
    ),
    source_reference(
        "Bazel Gazelle",
        "go_deps",
        "https://raw.githubusercontent.com/bazelbuild/bazel-gazelle/a1b7ff21027be138c00498d328fcd2af698e259a/internal/bzlmod/go_deps.bzl",
        "Lower selected Go modules into independently queryable external dependency nodes.",
        content_digest = "79e495feb25ad4b893780bcf8ae54142148c6b15034e34366b37881561a1c874",
    ),
]

_GO_EXAMPLE = [
    example(
        "go-comprehensive",
        name = "Go library, binary, tests, and locked module",
        use_when = "Use this when a Go module needs first-party packages, a runnable command, normalized tests, and an offline vendored dependency.",
    ),
]

_GO_BINARY_EXAMPLES = [
    example(
        "go-binary-minimal",
        name = "Minimal Go executable",
        use_when = "Start here for a runnable Go command with no external dependencies.",
    ),
] + _GO_EXAMPLE

go_dependencies = target_kind(
    docs = "Locked Go module graph read from go.mod or go.work checksum files and materialized from vendor sources.",
    attrs = _DEPENDENCY_INVENTORY_ATTRS + [
        attr("manifest", "string", default = "\"go.mod\"", docs = "Package-relative Go module manifest.", configurable = False),
        attr("workspace_file", "string", docs = "Package-relative go.work file for a multi-module workspace.", configurable = False),
        attr("sum_files", "list<string>", default = "[\"go.sum\"]", docs = "Package-relative checksum files that authenticate vendored module source versions.", configurable = False),
        attr("vendor_dir", "string", default = "\"vendor\"", docs = "Package-relative directory created by go mod vendor or go work vendor.", configurable = False),
        attr("resolver_inputs", "list<string>", default = "[]", docs = "Manifest, checksum, workspace, and vendor/modules.txt files supplied to the resolver.", configurable = False),
        attr("_go_resolved", "bool", default = "false", docs = "Resolver-owned marker for an expanded module graph.", configurable = False),
        attr("_go_module_targets", "list<string>", default = "[]", docs = "Resolver-owned generated module target names.", configurable = False),
        attr("_go_module_cache", "string", docs = "Resolver-owned workspace directory that native Go discovery lays out as the module cache for builds. When set, builds load modules from it instead of a vendor directory.", configurable = False),
        attr("_go_workspace_files", "list<string>", default = "[]", docs = "Resolver-owned workspace-relative member manifests, workspace files, checksums and local replacement manifests required by native version selection.", configurable = False),
        attr("_affected_srcs", "list<string>", docs = "Resolver-owned globs, relative to the package like `srcs`, of the files that select dependent tests in `struo query affected-tests`. Native Go discovery lists the module manifests, so other files in the tree select a test only when its Go files name them.", configurable = False),
        attr("srcs_exclude", "list<string>", default = "[]", docs = "Package-relative globs removed from `srcs` for test selection.", configurable = False),
        attr("_go_cache_files", "list<string>", default = "[]", docs = "Resolver-owned module cache metadata files, relative to the host module cache, snapshotted into `_go_module_cache`: each go.mod in the module graph and the zip hash of each module that provides a package.", configurable = False),
    ],
    deps = [dep("deps", ["go_module"], "Locked vendored modules emitted by the resolver.")],
    providers = ["go_dependency_set"],
    verbs = [verb("build", [])],
    tools = [_GO_TOOL],
    examples = _GO_EXAMPLE,
    source_references = _GO_DEPENDENCY_REFERENCES,
    resolver = _go_dependencies_resolver,
    impl = _go_dependencies_impl,
)

go_module = target_kind(
    docs = "One Go module generated from go_dependencies or native Go module discovery, read from a vendor directory, a local replacement, or a native download authenticated against go.sum.",
    attrs = _DEPENDENCY_INVENTORY_ATTRS + [
        attr("go", "string", docs = "Override path to the Go command used for authenticated acquisition.", configurable = False),
        attr("_go_toolchain", "map<string,string>", default = "{}", configurable = False),
        attr("_go_download_policy", "map<string,string>", default = "{}", configurable = False),
        attr("module_path", "string", required = True, docs = "Canonical Go module path.", configurable = False),
        attr("version", "string", docs = "Selected Go module version.", configurable = False),
        attr("checksum", "string", docs = "go.sum source checksum for the selected version.", configurable = False),
        attr("replacement_path", "string", docs = "Replacement module or local path from the vendor manifest.", configurable = False),
        attr("replacement_version", "string", docs = "Replacement module version from the vendor manifest.", configurable = False),
        attr("source_root", "string", required = True, docs = "Package-relative vendored module source root.", configurable = False),
        attr("packages", "list<string>", default = "[]", docs = "Vendored import paths owned by this module.", configurable = False),
        attr("_go_locked", "bool", default = "false", docs = "Resolver-owned marker proving locked generation.", configurable = False),
        attr("_go_sum_files", "list<string>", docs = "Resolver-owned workspace-relative checksum files authenticating a native module fetch, including go.work.sum and workspace member sums.", configurable = False),
        attr("_go_checksums", "list<string>", default = "[]", docs = "Resolver-owned authenticated checksum records acquired while proposing native updates, before publication.", configurable = False),
        attr("_go_source_files", "list<string>", default = "[]", docs = "Resolver-owned workspace-relative source files of a workspace member, vendored or locally replaced module found by native Go discovery.", configurable = False),
        attr("_go_cache_module", "string", docs = "Resolver-owned escaped `path@version` cache directory fetched and authenticated by native Go, then copied into source_root.", configurable = False),
    ],
    providers = ["go_module"],
    verbs = [verb("build", [])],
    tools = [_GO_TOOL],
    examples = _GO_EXAMPLE,
    source_references = _GO_DEPENDENCY_REFERENCES,
    impl = _go_module_impl,
)

go_source = target_kind(
    docs = "Reusable Go sources, embedded files, data, and dependencies compiled by another Go target.",
    attrs = _GO_COMPILE_ATTRS,
    deps = _GO_DEP_EDGES,
    providers = ["go_package"],
    verbs = [verb("build", [])],
    examples = _GO_EXAMPLE,
    source_references = _GO_SOURCE_REFERENCES,
    tools = [_GO_TOOL],
    impl = _go_source_impl,
)

go_library = target_kind(
    docs = "Go package compiled into an archive with build constraints, embedding, cgo, coverage, sanitizer, and cross-compilation controls.",
    attrs = _GO_COMPILE_ATTRS + [
        attr("x_defs", "map<string,string>", default = "{}", docs = "Bazel-compatible link-time definitions retained for embedded binary migrations.", configurable = False),
    ],
    deps = _GO_DEP_EDGES,
    providers = ["go_package"],
    verbs = [verb("build", ["library"])],
    examples = _GO_EXAMPLE,
    source_references = _GO_LIBRARY_REFERENCES,
    tools = [_GO_TOOL],
    impl = _go_library_impl,
)

go_binary = target_kind(
    docs = "Go executable, position-independent executable, plugin, C archive, or C shared library with build and run verbs.",
    attrs = _GO_COMPILE_ATTRS + _GO_LINK_ATTRS + [
        attr("args", "list<string>", default = "[]", docs = "Arguments passed by struo run.", configurable = False),
        attr("run_env", "map<string,string>", default = "{}", docs = "Environment variables passed by struo run.", configurable = False),
        attr("env_inherit", "list<string>", default = "[]", docs = "Host environment variable names inherited by struo run.", configurable = False),
    ],
    deps = _GO_DEP_EDGES,
    providers = ["go_package", "go_binary", "struo_executable", "c_provider", "native_linkable", "apple_linkable", "android_native_library"],
    verbs = [verb("build", ["binary"]), verb("run", ["default"], ["binary"])],
    examples = _GO_BINARY_EXAMPLES,
    source_references = _GO_BINARY_REFERENCES,
    tools = [_GO_TOOL],
    impl = _go_binary_impl,
)

go_test = target_kind(
    docs = "Go test package compiled once and run with exact filters, normalized results, native event records, and optional coverage.",
    attrs = _GO_COMPILE_ATTRS + _GO_LINK_ATTRS + [
        attr("args", "list<string>", default = "[]", docs = "Arguments passed to the generated Go test binary.", configurable = False),
        attr("test_env", "map<string,string>", default = "{}", docs = "Environment variables passed to the test runner.", configurable = False),
        attr("env_inherit", "list<string>", default = "[]", docs = "Host environment variable names inherited by the test runner.", configurable = False),
        attr("rundir", "string", docs = "Package-relative working directory for the test binary.", configurable = False),
        attr("_affected_mentions", "list<string>", docs = "Resolver-owned globs, relative to the package, of files `struo query affected-tests` searches for a changed path no target reads. A file that names the path selects this test. Native Go discovery searches the test's package directory.", configurable = False),
        attr("labels", "list<string>", default = "[]", docs = "Labels exposed through generic test discovery.", configurable = True),
        attr("timeout_ms", "int", docs = "Optional test timeout in milliseconds.", configurable = False),
        attr("cover_packages", "list<string>", default = "[]", docs = "Import path patterns included in coverage instrumentation.", configurable = False),
        attr("coverage_per_test", "bool", default = "false", docs = "Run each top-level test in an isolated process and collect attributed coverage for approximate selection. Complete evidence requires Linux strace with process tracing permission; otherwise coverage remains partial.", configurable = False),
        attr("fail_fast", "bool", default = "false", docs = "Stop after the first failing test.", configurable = False),
        attr("short", "bool", default = "false", docs = "Request short test mode.", configurable = False),
        attr("count", "int", default = "0", docs = "Run each selected test this many times when greater than zero.", configurable = False),
        attr("parallel", "int", default = "0", docs = "Maximum parallel tests inside the generated test binary when greater than zero.", configurable = False),
        attr("shuffle", "string", docs = "Go test shuffle setting, such as on, off, or a seed.", configurable = False),
    ],
    deps = _GO_DEP_EDGES + [dep("target_under_test", ["go_package"], "Buck-compatible library or binary sources composed into this test package.")],
    providers = ["go_package", "struo_test_info"],
    verbs = [verb("build", ["binary"]), verb("test", ["default", "test_results", "logs", "coverage"]), verb("test-discovery", ["test_inventory"])],
    examples = _GO_EXAMPLE,
    source_references = _GO_TEST_REFERENCES,
    tools = [_GO_TOOL],
    impl = _go_test_impl,
)

go_workspace = target_kind(
    docs = "Go module seed with Struo-owned module selection, package mapping and import traversal. Uses go/build only for source selection and cgo directives, never go list for graph acquisition. Respects go.work and emits first-party package, command and test targets with individual source fetches.",
    attrs = [
        attr("go", "string", docs = "Override path to the Go command used for discovery.", configurable = False),
        attr("goos", "string", docs = "Target operating system. Defaults to the effective Go setting.", configurable = False),
        attr("goarch", "string", docs = "Target architecture. Defaults to the effective Go setting.", configurable = False),
        attr("tags", "list<string>", default = "[]", docs = "Build tags used consistently for package selection and compilation.", configurable = False),
        attr("cgo", "bool", docs = "Enable cgo source selection and compilation. Defaults to the effective Go setting.", configurable = False),
        attr("metadata_refresh", "string", default = "\"declared-pins-v1\"", docs = "Nonblank metadata observation identity. Change it to request module metadata again instead of reusing saved answers.", configurable = False),
        attr("resolver_inputs", "list<string>", default = "[]", docs = "Package-relative text globs supplied to native integration resolution. Defaults to srcs when empty.", configurable = False),
        attr("_default_test_roots", "list<string>", default = "[]", docs = "Resolver-owned first-party test target names used by targetless test selection.", configurable = False),
    ],
    deps = [dep("deps", ["go_package", "go_resolution"], "First-party Go packages and commands emitted by native discovery.")],
    providers = ["go_workspace"],
    verbs = [verb("build", [])],
    tools = [_GO_TOOL],
    examples = [
        example(
            "go-module-native-project",
            name = "Go native integration seed",
            use_when = "Use this when a Go module should derive its package, command, and test targets from go.mod without a hand-written graph.",
        ),
    ],
    source_references = _GO_DEPENDENCY_REFERENCES,
    resolver = _go_workspace_resolver,
    impl = _go_workspace_impl,
)

go = native_project(
    target_kind = "go_workspace",
    docs = "Recognizes a native Go module from go.mod.",
    markers = ["go.mod"],
    target_name = "go",
    inputs = ["go.sum", "go.work", "go.work.sum", "vendor/modules.txt", "**/*.go"],
    exclude = ["vendor", "testdata", "node_modules"],
    input_exclude = [".git"],
    manifests = ["go.mod", "go.sum", "go.work", "go.work.sum", "vendor/modules.txt", "**/*.go"],
    on_match = "descend",
    requires_tools = ["go"],
)
