def _rust_history_bucket(version):
    # Cargo can co-resolve incompatible ranges. Prereleases remain exact rather
    # than guessing compatibility with a stable release.
    core = version.split("+")[0]
    if "-" in core:
        return core
    parts = core.split(".")
    if len(parts) != 3:
        return version
    for part in parts:
        if not part:
            return version
        for ch in part.elems():
            if ch not in "0123456789":
                return version
    if parts[0] != "0":
        return parts[0]
    return "0." + parts[1] if parts[1] != "0" else core

def _rust_action_history(ctx, step, target):
    attrs = ctx.get("attr") or {}
    env = attrs.get("rustc_env") or {}
    source = attrs.get("source") or ""
    version = attrs.get("version") or env.get("CARGO_PKG_VERSION") or ""
    name = _rust_action_subject(ctx)
    if type(source) != "string" or type(version) != "string" or type(name) != "string":
        return None
    if source:
        # Revisions and requested refs are changes to the same source, not a new
        # action. Strip userinfo before hashing so usernames/credentials are not
        # encoded in the identity, including ordinary git-over-SSH origins.
        owner = source.split("#")[0].split("?")[0]
        url = owner.split("://")
        if len(url) == 2:
            authority = url[1].split("/")[0]
            owner = url[0] + "://" + authority.split("@")[-1] + url[1][len(authority):]
        if owner in ["registry+https://github.com/rust-lang/crates.io-index", "sparse+https://index.crates.io/", "sparse+https://index.crates.io"]:
            owner = "cargo.crates-io"
        if "@" in owner or not version:
            return None
        bucket = _rust_history_bucket(version)
    else:
        # Source-less package-name declarations lack a portable origin. Keep
        # them ungrouped rather than guessing from labels or manifest paths.
        if attrs.get("package_name") and not attrs.get("cargo_package"):
            return None
        owner = ctx["label"]["id"]
        bucket = ""
    role = "build-tool" if _rust_attr(ctx, "_cargo_host_tool", False) else "product"
    resolver = attrs.get("_cargo_resolver") or ctx["label"]["id"]
    scoped_owner = action_history_key("struo.cargo.owner.v1", [ctx["label"].get("package") or "", resolver, owner])
    suffix = ctx.get("_action_suffix") or ""
    consumer = ctx.get("_history_consumer") or ""
    if suffix and not consumer:
        return None
    variant = action_history_key("struo.cargo.variant.v1", [suffix, consumer])
    if scoped_owner == None or variant == None:
        return None
    return action_history_key("struo.cargo.v1", [scoped_owner["key"], name, bucket, _rust_crate_name(ctx), step, target, role, variant["key"]])

def _rust_action_subject(ctx):
    attrs = ctx.get("attr") or {}
    env = attrs.get("rustc_env") or {}
    return attrs.get("package_name") or attrs.get("cargo_package") or env.get("CARGO_PKG_NAME") or ctx["label"]["name"]

def _rust_action_metadata(ctx, target, usage = "product", crate_type = ""):
    attrs = ctx.get("attr") or {}
    env = attrs.get("rustc_env") or {}
    version = attrs.get("version") or env.get("CARGO_PKG_VERSION") or ""
    if version == "0.0.0" and not attrs.get("version"):
        version = ""
    source = attrs.get("source") or ""
    origin = "git" if source.startswith("git+") else "registry" if (source.startswith("registry+") or source.startswith("sparse+")) else "workspace" if attrs.get("cargo_package") else "path"
    revision = source.split("#")[-1] if origin == "git" and "#" in source else ""
    package = _action_package("cargo", _rust_action_subject(ctx), version, revision, origin = origin) if version else None
    label = ""
    parts = target.split("-")
    if len(parts) >= 3:
        os = "Android" if "android" in parts or "androideabi" in parts else "Mac Catalyst" if "macabi" in parts else "Linux" if "linux" in parts else "macOS" if "darwin" in parts else "Windows" if "windows" in parts else "iOS" if "ios" in parts else ""
        if os:
            label = os + (" Simulator" if "sim" in parts else "") + " · " + parts[0]
    return _action_metadata(package = package, platforms = [_action_platform("rust", target, label, usage)] if target else [], context = [_action_context("cargo.crate_type", crate_type)] if crate_type else [])

def _rust_platform_usage(ctx, target, host_triple, crate_type):
    if crate_type == "proc-macro" or _rust_attr(ctx, "_cargo_host_tool", False):
        return "build-tool"
    return "product" if target and target != host_triple else ""

def _ascii_env_key(value):
    upper = "ABCDEFGHIJKLMNOPQRSTUVWXYZ"
    out = []
    for ch in value.elems():
        code = ord(ch)
        if code >= ord("a") and code <= ord("z"):
            out.append(upper[code - ord("a")])
        elif (code >= ord("A") and code <= ord("Z")) or (code >= ord("0") and code <= ord("9")):
            out.append(ch)
        else:
            out.append("_")
    return "".join(out)

# A Rust sysroot's `lib/rustlib` holds the standard library. Cargo's home,
# with its `credentials.toml`, is never an install root.
_RUST_TOOL = tool("rust", executables = ["rustc"], expose = ["bin", "lib"])

def _rust_metadata_suffix(ctx):
    return _ascii_env_key(ctx["label"]["id"])

def _rust_build_dir(ctx):
    return ctx.get("build_dir") or (".struo/out/" + ctx["label"]["id"])

def _rust_scratch_dir(ctx):
    return ctx.get("scratch_dir") or (".struo/tmp/analysis/" + ctx["label"]["id"])

def _rust_action_identifier(ctx, name):
    suffix = ctx.get("_action_suffix") or ""
    if suffix:
        return ctx["label"]["id"] + ":" + name + ":" + suffix
    return ctx["label"]["id"] + ":" + name

def _crate_name_from_label(ctx):
    return ctx["label"]["name"].replace("-", "_").replace(".", "_")

def _rust_attr(ctx, key, default):
    value = ctx["attr"].get(key)
    if value == None:
        return default
    return _rust_resolve_select(value, _rust_config_tokens(ctx, _rust_target_raw(ctx)), ctx["label"]["id"], key)

def _rust_target_raw(ctx):
    value = ctx["attr"].get("target")
    if value == None:
        return ""
    return value

def _is_select_shape(value):
    if type(value) != type({}):
        return False
    if len(value) != 1:
        return False
    inner = value.get("select")
    return type(inner) == type({})

def _rust_config_tokens(ctx, target):
    tokens = []
    if target:
        tokens.append(target)
        if "apple-darwin" in target:
            tokens.append("macos")
        elif "linux" in target:
            tokens.append("linux")
        elif "windows" in target:
            tokens.append("windows")
        if target.startswith("aarch64") or target.startswith("arm64"):
            tokens.extend(["arm64", "aarch64"])
        elif target.startswith("x86_64"):
            tokens.append("x86_64")
    else:
        os = host_os()
        arch = host_arch()
        tokens.append(os + "-" + arch)
        tokens.append(os)
        tokens.append(arch)
        if arch == "arm64":
            tokens.append(os + "-aarch64")
            tokens.append("aarch64")
    return _configuration_tokens(ctx, tokens)

def _rust_select_branch(branches, tokens, label_id, attr_name):
    for token in tokens:
        if token in branches:
            return token
    fail(label_id + ": select() on `" + attr_name + "` has no branch matching the Rust configuration and no `default`")

def _rust_resolve_select(value, tokens, label_id, attr_name):
    if _is_concat_value(value):
        return _concat_resolved([_rust_resolve_select(part, tokens, label_id, attr_name) for part in value["concat"]], label_id, attr_name)
    if _is_select_shape(value):
        branches = value["select"]
        key = _rust_select_branch(branches, tokens, label_id, attr_name)
        return _rust_resolve_select(branches[key], tokens, label_id, attr_name)
    if type(value) == type([]):
        return [_rust_resolve_select(item, tokens, label_id, attr_name) for item in value]
    if type(value) == type({}):
        return {k: _rust_resolve_select(v, tokens, label_id, attr_name) for k, v in value.items()}
    return value

def _rust_crate_name(ctx):
    return _rust_attr(ctx, "crate_name", _crate_name_from_label(ctx))

def _rust_crate_root(ctx, default_root):
    root = _package_relative(ctx, _rust_attr(ctx, "crate_root", default_root))
    staged = _rust_staged_sources(ctx)
    return staged["root"] + "/" + root if staged else root

# rustc finds modules next to the file that declares them, but files that
# targets in `srcs` generate sit in output directories. When `srcs` names any,
# every source is copied to its source tree path under one root, so the crate
# root and its modules find each other as in the source tree.
def _rust_staged_sources(ctx):
    tree = _rust_source_tree(ctx)
    if tree == None:
        return None
    root = _rust_stage(ctx, tree)
    return {"root": root, "files": [root + "/" + path for path in tree], "tree": tree}

# The files of `ctx`'s `srcs` by their source tree path, or None when `srcs`
# names no generated files outside `skip`.
def _rust_source_tree(ctx, skip = {}):
    tree_paths = {}
    for provider in (ctx.get("deps_by_role") or {}).get("srcs") or []:
        named = provider.get("source_tree_paths") or {}
        for path in provider.get("files") or []:
            if path not in skip:
                tree_paths[path] = named.get(path) or _package_relative(ctx, _basename(path))
    if not tree_paths:
        return None
    return {tree_paths.get(path, path): path for path in _rust_package_glob(ctx, ctx["srcs"]) if path not in skip}

# Copy each file of `tree`, keyed by its source tree path, under one root.
# Files whose path ends with their tree path are copied together.
def _rust_stage(ctx, tree):
    root = ctx["build_dir"] + "/srcs"
    groups = {}
    for path, source in tree.items():
        if source == path or source.endswith("/" + path):
            prefix = source[:len(source) - len(path)].rstrip("/")
            groups[prefix] = groups.get(prefix, []) + [source]
        else:
            copy_path(source, root + "/" + path, inputs = [source], display_name = "Stage " + path)
    for prefix, sources in groups.items():
        copy_path(sources, root, kind = "files", strip_prefix = prefix, inputs = sources, identifier = "rust_stage_sources:" + root + ":" + prefix, display_name = "Stage Rust sources · " + ctx["label"]["name"], source_files = _action_source_files([source for source in sources if not source.startswith(".struo/")]))
    return root

def _rust_materialized_cargo_sources(ctx):
    host_root = _rust_attr(ctx, "_cargo_source_root", "")
    output_root = _rust_attr(ctx, "_cargo_materialized_source_root", "")
    if not host_root or not output_root:
        return []
    materialize_host_tree(_workspace_absolute(host_root), output_root)
    inputs = [output_root]
    for destination, source in _rust_attr(ctx, "_cargo_build_script_sources", {}).items():
        materialize_host_file(source, destination)
        inputs.append(destination)
    return inputs

def _rust_source_dep_roots(ctx):
    return _unique([dep["source_root"] for dep in _rust_dependency_role(ctx, "source_deps") if dep.get("source_root")])

def _rust_sources(ctx, crate_root, materialized_sources = []):
    if materialized_sources:
        return _unique(materialized_sources)
    dep_roots = _rust_source_dep_roots(ctx)
    if dep_roots:
        return dep_roots
    staged = _rust_staged_sources(ctx)
    if staged:
        return _unique([path for path in staged["files"] if path.endswith(".rs")] + [crate_root])
    resolved = ctx["attr"].get("_resolved_sources")
    srcs = _filter_by_extensions(resolved if resolved != None else _rust_package_glob(ctx, ctx["srcs"]), [".rs"])
    if crate_root not in srcs:
        srcs.append(crate_root)
    return _unique(srcs)

def _rust_source_inputs(ctx, materialized_sources = []):
    if materialized_sources:
        return _unique(materialized_sources)
    dep_roots = _rust_source_dep_roots(ctx)
    if dep_roots:
        return dep_roots
    staged = _rust_staged_sources(ctx)
    if staged:
        return staged["files"]
    resolved = ctx["attr"].get("_resolved_source_inputs")
    if resolved != None:
        return resolved
    return _rust_package_glob(ctx, ctx["srcs"])

def _rust_package_glob(ctx, patterns):
    return glob(patterns, exclude = _rust_attr(ctx, "srcs_exclude", []))

def _rust_glob_attr(ctx, key):
    return _file_globs(_rust_attr(ctx, key, []))

def _rust_env_file_inputs(ctx):
    resolved = ctx["attr"].get("_resolved_env_file_inputs")
    if resolved != None:
        return resolved
    return _rust_glob_attr(ctx, "rustc_env_files")

def _rust_data_inputs(ctx):
    resolved = ctx["attr"].get("_resolved_data_inputs")
    if resolved != None:
        return resolved
    return _rust_glob_attr(ctx, "data")

def _rust_compile_data_inputs(ctx):
    resolved = ctx["attr"].get("_resolved_compile_data_inputs")
    if resolved != None:
        return resolved
    return _file_globs(_rust_attr(ctx, "compile_data", []), exclude = _rust_attr(ctx, "srcs_exclude", []))

def _rust_extra_inputs(ctx):
    return _unique(
        _rust_attr(ctx, "_extra_inputs", []) +
        _rust_compile_data_inputs(ctx) +
        _rust_env_file_inputs(ctx)
    )

def _rust_build_script_inputs(ctx):
    resolved = ctx["attr"].get("_resolved_build_script_inputs")
    if resolved != None:
        return resolved
    dep_roots = _rust_source_dep_roots(ctx)
    if dep_roots:
        return _unique(dep_roots + _rust_glob_attr(ctx, "build_script_data"))
    return _unique(
        _rust_package_glob(ctx, _rust_attr(ctx, "_build_script_inputs", [])) +
        _rust_glob_attr(ctx, "build_script_data")
    )

def _rust_target(ctx):
    return _rust_target_raw(ctx)

def _rust_executable_os(target):
    if not target:
        return _struo_normalize_os(host_os())
    if "linux" in target:
        return "linux"
    if "darwin" in target or "apple" in target:
        return "darwin"
    if "windows" in target:
        return "windows"
    if "android" in target:
        return "android"
    return ""

def _rust_executable_architecture(target):
    if not target:
        return _struo_normalize_architecture(host_arch())
    return _struo_normalize_architecture(target.split("-")[0])

def _host_exe(name):
    if host_os() == "windows":
        return name + ".exe"
    return name

def _rustc_verbose_version(rustc):
    return host_command([rustc, "--version", "--verbose"]).strip()

def _rustc_toolchain(target):
    rustc_probe = _rust_which("rustc")
    sysroot = host_command([rustc_probe, "--print", "sysroot"]).strip()
    rustc = sysroot + "/bin/" + _host_exe("rustc")
    version = _rustc_verbose_version(rustc)
    host_triple = _rust_host_triple_from_version(version)
    identity = "struo.rust.rustc.v3\x00" + portable_tool_path(rustc) + "\x00" + version + "\x00target\x00" + target
    distribution = host_env("STRUO_BOOTSTRAP_ENVIRONMENT")
    if distribution:
        identity += "\x00distribution\x00" + distribution
    host_libc = _struo_host_libc()
    if host_libc:
        identity += "\x00host-libc\x00" + host_libc
    return (rustc, identity, host_triple)

def _rust_execution_tool(rustc, name = "rustc"):
    return portable_tool_path(_rust_bound_tool(rustc, name))

def _rust_bound_tool(rustc, name):
    return execution_tool(
        _parent_dir(rustc) + "/" + _host_exe(name),
        resolve = ["rustc", "--print", "sysroot"],
        suffix = "bin/" + _host_exe(name),
    )

def _rust_action_resources(jobs = 1):
    execution = execution_context()
    executor = (execution.get("executor") or execution.get("provider")) if execution else "local"
    # Isolated workers enforce this allocation as a hard limit, rather than
    # using it only as an estimate for local admission.
    memory = 2 * 1024 * 1024 * 1024 if executor != "local" else jobs * 512 * 1024 * 1024
    return {"cpu_slots": jobs, "memory_bytes": memory}

# Local Unix executions share a POSIX jobserver with the scheduler, so native
# build scripts (cc, cmake, autotools) reserve one guaranteed CPU slot and
# borrow idle cores up to `NUM_JOBS` without blocking unrelated compiles.
# Remote workers and Windows have no shared jobserver, so they reserve `jobs`.
def _rust_build_script_resources(ctx):
    jobs = _rust_build_script_jobs(ctx)
    execution = execution_context()
    executor = (execution.get("executor") or execution.get("provider")) if execution else "local"
    if executor == "local" and host_os() != "windows":
        return {"cpu_slots": 1, "memory_bytes": 512 * 1024 * 1024}
    return _rust_action_resources(jobs)

def _rust_host_triple_from_version(version):
    for line in version.split("\n"):
        if line.startswith("host: "):
            return line[len("host: "):].strip()
    return ""

def _rust_linker(ctx, crate_type, target, host_triple):
    if crate_type != "bin" and crate_type != "staticlib" and crate_type != "cdylib" and crate_type != "dylib" and crate_type != "proc-macro":
        return ([], "")
    linker = _rust_attr(ctx, "linker", "")
    if not linker and "android" in target:
        linker = _rust_android_linker(ctx, target)
    if not linker and host_os() != "windows" and (not target or target == host_triple):
        linker = _rust_which("cc")
    if not linker:
        return ([], "")
    return (["-C", "linker=" + linker], "\x00linker\x00" + linker + "\x00target\x00" + target)

def _rust_android_tool_prefix(target):
    if target.startswith("aarch64"):
        return "aarch64-linux-android"
    if target.startswith("armv7"):
        return "armv7a-linux-androideabi"
    if target.startswith("i686"):
        return "i686-linux-android"
    if target.startswith("x86_64"):
        return "x86_64-linux-android"
    return ""

def _rust_android_ndk_root(ctx):
    return _rust_attr(ctx, "android_ndk", "") or host_env("ANDROID_NDK_HOME")

def _rust_android_ndk_tool_dir(ctx):
    ndk = _rust_android_ndk_root(ctx)
    if not ndk:
        return ""
    candidates = []
    os = host_os()
    arch = host_arch()
    if os == "macos":
        candidates.extend(["darwin-" + arch, "darwin-arm64", "darwin-x86_64"])
    elif os == "linux":
        candidates.extend(["linux-" + arch, "linux-x86_64", "linux-arm64"])
    elif os == "windows":
        candidates.extend(["windows-" + arch, "windows-x86_64"])
    for tag in _unique(candidates):
        directory = ndk + "/toolchains/llvm/prebuilt/" + tag + "/bin"
        if host_file_exists(directory + "/" + _host_exe("clang")):
            return directory
    fail(ctx["label"]["id"] + ": Android Native Development Kit under `" + ndk + "` has no usable LLVM prebuilt for this host")

def _rust_android_linker(ctx, target):
    prefix = _rust_android_tool_prefix(target)
    if not prefix:
        fail(ctx["label"]["id"] + ": set `linker`; Struo could not infer an Android Native Development Kit linker for target `" + target + "`")
    tool_dir = _rust_android_ndk_tool_dir(ctx)
    if not tool_dir:
        fail(ctx["label"]["id"] + ": set `android_ndk`, ANDROID_NDK_HOME, or `linker` so Struo can find the Android Native Development Kit linker")
    api = str(_rust_attr(ctx, "android_api", 23))
    return tool_dir + "/" + prefix + api + "-clang"

def _rust_android_compile_env(ctx, target):
    if "android" not in target:
        return {}
    tool_dir = _rust_android_ndk_tool_dir(ctx)
    env = {}
    ndk = _rust_android_ndk_root(ctx)
    if ndk:
        env["ANDROID_NDK_HOME"] = ndk
    path = _rust_tool_path([tool_dir + "/" + _host_exe("clang")])
    if path:
        env["PATH"] = path
    return env

def _rust_feature_cfg_arg(feature):
    return "--cfg=feature=\"" + feature + "\""

def _rust_feature_flags(ctx):
    flags = []
    features = []
    features.extend(_rust_attr(ctx, "features", []))
    features.extend(_rust_attr(ctx, "crate_features", []))
    for feature in _unique(features):
        flags.append(_rust_feature_cfg_arg(feature))
    return flags

def _is_absolute_path(path):
    if not path:
        return False
    if path.startswith("/") or path.startswith("\\"):
        return True
    return len(path) >= 3 and path[1] == ":" and (path[2] == "/" or path[2] == "\\")

def _is_response_path_arg(arg):
    if not arg:
        return False
    if _is_absolute_path(arg):
        return True
    return arg.startswith(".") or "/" in arg or "\\" in arg

def _rust_response_path_arg(arg):
    if _is_response_path_arg(arg):
        return arg.replace("\\", "/")
    return arg

def _split_once(value, separator):
    for index in range(len(value)):
        if value[index:index + len(separator)] == separator:
            return [value[:index], value[index + len(separator):]]
    return []

def _rust_response_extern_arg(arg):
    parts = _split_once(arg, "=")
    if len(parts) != 2:
        return arg
    return parts[0] + "=" + _rust_response_path_arg(parts[1])

def _rust_response_search_path_arg(arg):
    parts = _split_once(arg, "=")
    if len(parts) != 2:
        return _rust_response_path_arg(arg)
    return parts[0] + "=" + _rust_response_path_arg(parts[1])

def _rust_response_arg(arg):
    if arg.startswith("--extern="):
        return "--extern=" + _rust_response_extern_arg(arg[len("--extern="):])
    if arg.startswith("--out-dir="):
        return "--out-dir=" + _rust_response_path_arg(arg[len("--out-dir="):])
    if arg.startswith("-L") and arg != "-L":
        return "-L" + _rust_response_search_path_arg(arg[2:])
    return _rust_response_path_arg(arg)

def _rust_response_file_args(ctx, args, name):
    # On Windows the command line passed to rustc can exceed the operating
    # system limit once a crate accumulates enough --extern and -L flags from
    # its dependency graph. Route the full argument list through a rustc
    # response file so only `@path` ends up on the command line. Other hosts
    # have generous limits, so the arguments stay inline there.
    #
    # The routing is intentionally unconditional on Windows rather than gated on
    # an estimated argv length. Estimating the command line length is fragile
    # (it has to account for quoting and process startup overhead, and getting
    # it wrong reintroduces the spawn failure this guards against), while the
    # cost of always routing is one small file write per compile. It does not
    # grow the action cache surface either: the arguments already participate in
    # the action digest, just by way of the response file contents instead of
    # the inline argv.
    if host_os() != "windows" or not args:
        return args
    path = _rust_scratch_dir(ctx) + "/" + _rust_declared_output(ctx, name)
    response_args = []
    mode = ""
    for arg in args:
        if mode == "path":
            response_args.append(_rust_response_path_arg(arg))
            mode = ""
            continue
        if mode == "extern":
            response_args.append(_rust_response_extern_arg(arg))
            mode = ""
            continue
        if mode == "search":
            response_args.append(_rust_response_search_path_arg(arg))
            mode = ""
            continue
        response_args.append(_rust_response_arg(arg))
        if arg == "-o" or arg == "--out-dir":
            mode = "path"
        elif arg == "--extern":
            mode = "extern"
        elif arg == "-L":
            mode = "search"
    return [
        cmd_args(
            args = response_args,
            use_arg_file = {
                "path": path,
                "format": "line-delimited",
                "arg_format": "@{}",
            },
        ),
    ]

def _rust_materialized_cwd_arg(arg):
    if arg.startswith(".struo/"):
        return execution_path(arg)
    parts = _split_once(arg, "=")
    if len(parts) == 2 and parts[1].startswith(".struo/"):
        return parts[0] + "=" + execution_path(parts[1])
    return arg

# Crates compiled from copied sources name them by absolute path, which rustc
# records in the artifact. Spelling the execution root as `.`, as rules_rust
# does, keeps a crate's bytes, and so its consumers' keys, the same in every
# checkout. Outside any response file so the runner resolves the marker.
def _rust_remap_execution_root_args():
    return ["--remap-path-prefix=" + execution_path(".") + "=."]

def _rust_user_flags(ctx):
    return _rust_attr(ctx, "rustc_flags", [])

# Cargo profile settings reach the compiler like user flags but, as in Cargo,
# stay out of the `CARGO_ENCODED_RUSTFLAGS` a build script sees.
def _rust_codegen_flags(ctx):
    return _rust_attr(ctx, "_cargo_profile_flags", []) + _rust_user_flags(ctx)

def _cargo_unit_debug_enabled(ctx):
    debug = _rust_codegen_flag(_rust_codegen_flags(ctx), "debuginfo")
    return _rust_attr(ctx, "_cargo_profile_debug", True) or debug not in ("", "0", "none", "false", "n", "no", "off")

def _cargo_implicit_strip_flags(ctx, deps):
    if _rust_attr(ctx, "_cargo_profile_strip_explicit", True) or _cargo_unit_debug_enabled(ctx):
        return []
    if _rust_codegen_flag(_rust_user_flags(ctx), "strip"):
        return []
    for dep in deps:
        if dep.get("cargo_profile_debug", True):
            return []
    return ["-Cstrip=debuginfo"]

def _rust_encoded_rustflags(ctx):
    return "\x1f".join(_rust_user_flags(ctx))

def _rust_which(name, optional = False):
    path = host_env("STRUO_BOOTSTRAP_PATH")
    if not path:
        return host_which_optional(name) if optional else host_which(name)
    for directory in path.split(":"):
        candidate = directory + "/" + name
        if host_file_exists(candidate):
            return candidate
    if optional:
        return ""
    fail("The selected Rust distribution does not provide " + name)

def _rust_host_env(keys):
    env = {}
    for key in keys:
        value = host_env(key)
        if value:
            env[key] = value
    return env

def _rust_windows_tool_env():
    if host_os() != "windows":
        return {}
    env = _rust_host_env([
        "COMSPEC",
        "INCLUDE",
        "LIB",
        "LIBPATH",
        "PATHEXT",
        "PROCESSOR_ARCHITECTURE",
        "PROCESSOR_ARCHITEW6432",
        "ProgramFiles",
        "ProgramFiles(x86)",
        "ProgramW6432",
        "SystemDrive",
        "SystemRoot",
        "TEMP",
        "TMP",
        "UCRTVersion",
        "UniversalCRTSdkDir",
        "VCINSTALLDIR",
        "VCToolsInstallDir",
        "VSINSTALLDIR",
        "VSCMD_ARG_HOST_ARCH",
        "VSCMD_ARG_TGT_ARCH",
        "VSCMD_VER",
        "VisualStudioVersion",
        "WindowsSdkBinPath",
        "WindowsSdkDir",
        "WindowsSDKLibVersion",
        "WindowsSdkVerBinPath",
        "WindowsSDKVersion",
    ])
    path = host_env("PATH") or host_env("Path")
    if path:
        env["PATH"] = path
    return env

def _rust_unix_tool_dirs():
    path = host_env("STRUO_BOOTSTRAP_PATH")
    if path:
        return path.split(":")
    os = host_os()
    if os == "macos":
        return ["/usr/bin", "/bin", "/usr/sbin", "/sbin", "/Library/Apple/usr/bin"]
    if os == "linux":
        return ["/usr/bin", "/bin", "/usr/sbin", "/sbin"]
    return []

# A fixed search path for processes Struo launches from a target's own
# artifacts, such as a test binary or `struo run`. Programs that shell out to
# `sh`, `git`, or a pager find nothing under Struo's cleared environment, yet
# inheriting the host's PATH would make the action depend on whatever happens
# to be installed. The standard system directories are the same everywhere the
# platform runs, so they stay part of the action key without importing the
# host's configuration. Windows processes also need `SystemRoot`: without it
# Winsock cannot initialize and every socket fails with os error 10106.
def _rust_process_env():
    if host_os() == "windows":
        tools = _rust_windows_tool_env()
        return {key: tools[key] for key in ["PATH", "SystemRoot"] if tools.get(key)}
    path = ":".join(_rust_unix_tool_dirs())
    return {"PATH": path} if path else {}

def _rust_tool_path(tools):
    dirs = []
    for tool in tools:
        directory = _parent_dir(tool)
        if directory:
            dirs.append(directory)
    dirs.extend(_rust_unix_tool_dirs())
    return ":".join(_unique(dirs))

def _rust_path_separator():
    return ";" if host_os() == "windows" else ":"

def _rust_merge_paths(primary, fallback):
    if not primary:
        return fallback
    if not fallback:
        return primary
    separator = _rust_path_separator()
    return separator.join(_unique(primary.split(separator) + fallback.split(separator)))

def _rust_merge_env_lower_precedence(env, fallback_env):
    for key, value in fallback_env.items():
        if key == "PATH":
            path = _rust_merge_paths(env.get("PATH") or "", value)
            if path:
                env["PATH"] = path
        elif key not in env:
            env[key] = value

def _rust_c_tool_env(target, host_triple):
    env = {}
    if host_os() == "windows" or target != host_triple:
        return env
    cc = _rust_which("cc")
    if cc:
        env["CC"] = cc
    ar = _rust_which("ar")
    if ar:
        env["AR"] = ar
    ranlib = _rust_which("ranlib", optional = True)
    if ranlib:
        env["RANLIB"] = ranlib
    pkg_config = _rust_which("pkg-config", optional = True)
    if pkg_config:
        env["PKG_CONFIG"] = pkg_config
    path = _rust_tool_path([cc, ar, _rust_which("as", optional = True), _rust_which("ld", optional = True), ranlib, pkg_config])
    if path:
        env["PATH"] = path
    return env

def _rust_cap_lints(ctx):
    value = _rust_attr(ctx, "cap_lints", "")
    if value:
        return ["--cap-lints", value]
    return []

def _rust_env_from_files(ctx):
    env = {}
    for path in _rust_env_file_inputs(ctx):
        content = host_file_read(_workspace_absolute(path))
        for line in content.split("\n"):
            stripped = line.strip()
            if not stripped or stripped.startswith("#"):
                continue
            parts = _split_once(stripped, "=")
            if len(parts) != 2:
                fail(ctx["label"]["id"] + ": rustc_env_files entry `" + path + "` contains a non-empty line without `=`")
            env[parts[0]] = parts[1]
    return env

def _rust_env(ctx):
    env = _rust_env_from_files(ctx)
    for key, value in _rust_attr(ctx, "env", {}).items():
        env[key] = value
    for key, value in _rust_attr(ctx, "rustc_env", {}).items():
        env[key] = value
    return env

def _workspace_absolute(path):
    if not path or _is_absolute_path(path):
        return path
    root = workspace_root()
    if not root:
        return path
    if path == ".":
        return root
    return root + "/" + path

# A workspace path as a command value that resolves against the execution
# root at launch, so action keys stay the same in every checkout.
def _rust_execution_absolute(path):
    if not path or _is_absolute_path(path) or ".." in path.replace("\\", "/").split("/"):
        return _workspace_absolute(path)
    return execution_path(path)

def _rust_bin_exe_deps(ctx):
    return _rust_dependency_role(ctx, "bin_deps")

# Cargo exposes every binary of the package under test to its integration
# tests as `CARGO_BIN_EXE_<name>`, so a test can spawn the executable it
# exercises. The value has to be absolute because the test process picks its
# own working directory, and it resolves against the execution root rather
# than this machine's workspace so a sandboxed or remote action names the
# staged copy instead of a path that only exists here.
def _rust_bin_exe_env(ctx):
    env = {}
    for dep in _rust_bin_exe_deps(ctx):
        binary = dep.get("binary")
        name = dep.get("binary_name") or dep.get("crate_name")
        if binary and name:
            env["CARGO_BIN_EXE_" + name] = execution_path(binary)
    return env

def _rust_bin_exe_inputs(ctx):
    return _unique([
        dep["binary"]
        for dep in _rust_bin_exe_deps(ctx)
        if dep.get("binary")
    ])

def _rust_cargo_config_env(ctx):
    return _rust_attr(ctx, "cargo_config_env", {})

def _rust_compile_env(ctx):
    env = _rust_env(ctx)
    _rust_merge_env_lower_precedence(env, _rust_bin_exe_env(ctx))
    _rust_merge_env_lower_precedence(env, _rust_cargo_config_env(ctx))
    for key, value in _rust_windows_tool_env().items():
        if key not in env:
            env[key] = value
    manifest_dir = env.get("CARGO_MANIFEST_DIR")
    if manifest_dir:
        env["CARGO_MANIFEST_DIR"] = _rust_execution_absolute(_rust_manifest_dir(ctx, manifest_dir))
    for key, value in _rust_cargo_package_env(ctx).items():
        if key not in env:
            env[key] = _rust_execution_absolute(value) if key == "CARGO_MANIFEST_DIR" else value
    return env

# What Cargo sets for the package a first-party crate belongs to, recorded by
# the cargo_dependencies resolver for each workspace member.
def _rust_cargo_package_env(ctx):
    package = _rust_attr(ctx, "cargo_package", "")
    if not package:
        return {}
    for dependency_set in _rust_declared_deps(ctx):
        env = (dependency_set.get("workspace_package_env") or {}).get(package)
        if env:
            return env
    return {}

def _rust_manifest_dir(ctx, manifest_dir):
    if not manifest_dir or manifest_dir.startswith("/"):
        return manifest_dir
    package = ctx["label"]["package"]
    if manifest_dir == ".":
        return package or "."
    if manifest_dir.startswith("./"):
        suffix = manifest_dir[2:]
        if package and suffix:
            return package + "/" + suffix
        return package or suffix
    if package and (manifest_dir == package or manifest_dir.startswith(package + "/")):
        return manifest_dir
    return _package_relative(ctx, manifest_dir)

def _rust_compile_action_env(ctx, target, host_triple):
    env = _rust_compile_env(ctx)
    _rust_merge_env_lower_precedence(env, _rust_android_compile_env(ctx, target or host_triple))
    _rust_merge_env_lower_precedence(env, _rust_c_tool_env(target or host_triple, host_triple))
    return env

def _rustc_sysroot(rustc):
    return _parent_dir(_parent_dir(rustc))

def _rustc_libraries(rustc):
    lib = _rustc_sysroot(rustc) + "/lib"
    return [lib + "/" + name for name in host_read_dir(lib) if name.startswith("librustc_driver") or name.startswith("rustc_driver") or name.startswith("libLLVM") or name.startswith("LLVM")]

def _rustc_runtime_dirs(rustc, host_triple):
    if host_os() != "windows":
        return []
    sysroot = _rustc_sysroot(rustc)
    if not sysroot or not host_triple:
        return []
    return [
        sysroot + "/bin",
        sysroot + "/lib/rustlib/" + host_triple + "/bin",
    ]

# Mirrors what the rustup proxy sets for Cargo, since Struo runs the sysroot's
# rustc directly. On macOS, linkers bundled with the toolchain, such as
# rust-lld for wasm and bare-metal targets, load libLLVM from the sysroot's
# lib directory through the dynamic loader's fallback path.
def _rust_add_rustc_runtime_env(env, rustc, host_triple):
    if host_os() == "macos":
        configured = env.get("DYLD_FALLBACK_LIBRARY_PATH") or ""
        # Setting the variable replaces dyld's built-in fallback, so keep the
        # system part of it when the target does not configure its own.
        env["DYLD_FALLBACK_LIBRARY_PATH"] = _rust_merge_paths(_rustc_sysroot(rustc) + "/lib", configured or "/usr/local/lib:/usr/lib")
        return
    if host_os() != "windows":
        return
    path = _rust_path_separator().join(_rustc_runtime_dirs(rustc, host_triple))
    if path:
        env["PATH"] = _rust_merge_paths(path, env.get("PATH") or "")

def _rust_target_args(target):
    if target:
        return ["--target", target]
    return []

def _rust_compile_target_args(target, host_triple):
    if target and target != host_triple:
        return _rust_target_args(target)
    return []

def _rust_proc_macro_codegen_args(crate_type):
    if crate_type == "proc-macro":
        return ["-C", "prefer-dynamic"]
    return []

def _rust_cfg_env(rustc, target):
    argv = [rustc, "--print", "cfg"]
    argv.extend(_rust_target_args(target))
    values = {}
    flags = []
    for line in host_command(argv).split("\n"):
        if not line:
            continue
        if "=\"" in line and _ends_with(line, "\""):
            parts = line.split("=\"")
            key = parts[0]
            value = parts[1][:len(parts[1]) - 1]
            if key not in values:
                values[key] = []
            values[key].append(value)
        else:
            flags.append(line)
    env = {}
    for key, cfg_values in values.items():
        env["CARGO_CFG_" + _ascii_env_key(key)] = ",".join(_unique(cfg_values))
    for flag in flags:
        env["CARGO_CFG_" + _ascii_env_key(flag)] = ""
    return env

def _rust_linker_flags(ctx):
    flags = []
    for flag in _rust_attr(ctx, "linker_flags", []):
        flags.extend(["-C", "link-arg=" + flag])
    return flags

def _rust_native_linkopts(ctx):
    return _unique(
        _rust_attr(ctx, "native_linkopts", []) +
        _rust_attr(ctx, "exported_linker_flags", []) +
        _rust_attr(ctx, "exported_post_linker_flags", [])
    )

def _rust_native_dep_link_inputs(deps):
    out = []
    for dep in deps:
        out.extend(dep.get("transitive_native_link_inputs") or [])
        if dep.get("c_provider"):
            out.extend(_transitive_list(dep.get("transitive_static_libraries")))
            out.extend(_transitive_list(dep.get("transitive_dynamic_libraries")))
    return _unique(out)

def _rust_native_dep_linkopts(deps):
    out = []
    for dep in deps:
        out.extend(dep.get("transitive_native_linkopts") or [])
        if dep.get("c_provider"):
            out.extend(dep.get("transitive_linkopts") or [])
    return _unique(out)

def _rust_native_dep_link_args(deps):
    args = []
    for value in _rust_native_dep_link_inputs(deps) + _rust_native_dep_linkopts(deps):
        args.extend(["-C", "link-arg=" + value])
    return args

def _rust_linker_script(ctx):
    linker_script = _rust_attr(ctx, "linker_script", "")
    if not linker_script:
        return ([], [])
    path = _package_relative(ctx, linker_script)
    return (["-C", "link-arg=-T" + path], [path])

def _rust_aliases(ctx):
    aliases = {}
    for key, value in _rust_attr(ctx, "aliases", {}).items():
        aliases[key] = value
    for local_name, dep_name in _rust_attr(ctx, "named_deps", {}).items():
        aliases[dep_name] = local_name
    for key, value in _rust_attr(ctx, "crate_aliases", {}).items():
        aliases[key] = value
    return aliases

def _rust_reject_unsupported_attrs(ctx, keys):
    for key in keys:
        value = _rust_attr(ctx, key, None)
        if value == None:
            continue
        if type(value) == type("") and value == "":
            continue
        if type(value) == type([]) and len(value) == 0:
            continue
        if type(value) == type({}) and len(value) == 0:
            continue
        if value == False:
            continue
        fail(ctx["label"]["id"] + ": attribute `" + key + "` is declared for Buck or Bazel parity but is not implemented by this target kind yet")

_RUST_UNSUPPORTED_COMMON_ATTRS = [
    "default_deps",
    "doc_deps",
    "doc_env",
    "doc_link_style",
    "doc_linker_flags",
    "doc_named_deps",
    "link_deps",
    "link_style",
    "mapped_srcs",
    "proc_macro_deps",
    "rpath",
    "runtime_dependency_handling",
    "rustdoc_flags",
]

def _rust_dep_identity(dep):
    return dep.get("label_id") or dep.get("package_name") or dep.get("crate_name") or ""

def _rust_dep_matches(dep, name):
    label_id = dep.get("label_id") or ""
    if label_id == name:
        return True
    if label_id:
        parts = label_id.split("/")
        if parts[len(parts) - 1] == name:
            return True
    return dep.get("package_name") == name or dep.get("crate_name") == name

def _rust_append_unique_dep(out, seen, dep):
    identity = _rust_dep_identity(dep)
    if not identity:
        identity = "dep-" + str(len(out))
    if identity in seen:
        return
    seen[identity] = True
    out.append(dep)

def _rust_select_dependency_set(dependency_sets, packages, label_id):
    selected = []
    seen = {}
    for package in packages:
        matches = []
        for dependency_set in dependency_sets:
            for dep in dependency_set.get("deps") or []:
                if _rust_dep_matches(dep, package):
                    matches.append(dep)
        if len(matches) == 0:
            fail(label_id + ": cargo dependency `" + package + "` was not found in cargo_dependencies deps")
        if len(matches) > 1:
            fail(label_id + ": cargo dependency `" + package + "` matched multiple cargo_dependencies entries")
        _rust_append_unique_dep(selected, seen, matches[0])
    return selected

def _rust_cargo_package_name(ctx):
    package = _rust_attr(ctx, "cargo_package", "")
    if package:
        return package
    package = _rust_env(ctx).get("CARGO_PKG_NAME")
    if package:
        return package
    return ""

def _rust_dependency_role(ctx, name):
    return (ctx.get("deps_by_role") or {}).get(name) or []

def _rust_build_deps(ctx):
    deps = []
    seen = {}
    for dep in _rust_dependency_role(ctx, "build_deps"):
        _rust_append_unique_dep(deps, seen, dep)
    package = _rust_cargo_package_name(ctx)
    if not package or not _rust_attr(ctx, "build_script", ""):
        return deps
    for dependency_set in _rust_declared_deps(ctx):
        if not dependency_set.get("dependency_set"):
            continue
        for dep in (dependency_set.get("workspace_build_deps") or {}).get(package) or []:
            _rust_append_unique_dep(deps, seen, dep)
    return deps

def _rust_declared_deps(ctx):
    return ctx["deps"] + _rust_dependency_role(ctx, "proc_macro_deps") + _rust_dependency_role(ctx, "link_deps")

def _rust_resolved_deps(ctx, include_dev = False):
    direct = []
    dependency_sets = []
    seen = {}
    for dep in _rust_declared_deps(ctx):
        if dep.get("dependency_set"):
            dependency_sets.append(dep)
        else:
            _rust_append_unique_dep(direct, seen, dep)
    package = _rust_cargo_package_name(ctx)
    matched_package = False
    if package:
        for dependency_set in dependency_sets:
            workspace_deps = dependency_set.get("workspace_deps") or {}
            if package not in workspace_deps:
                continue
            matched_package = True
            for dep in workspace_deps.get(package) or []:
                _rust_append_unique_dep(direct, seen, dep)
            if include_dev:
                for dep in (dependency_set.get("workspace_dev_deps") or {}).get(package) or []:
                    _rust_append_unique_dep(direct, seen, dep)
    if not matched_package:
        for dependency_set in dependency_sets:
            if dependency_set.get("workspace_deps"):
                continue
            for dep in dependency_set.get("deps") or []:
                _rust_append_unique_dep(direct, seen, dep)
    return direct

def _rust_dep_crate_name(dep, aliases):
    label_id = dep.get("label_id")
    package_name = dep.get("package_name")
    crate_name = dep.get("crate_name")
    extern_name = dep.get("extern_name")
    if label_id and label_id in aliases:
        return aliases[label_id]
    if label_id:
        label_parts = label_id.split("/")
        short_label = label_parts[len(label_parts) - 1]
        if short_label in aliases:
            return aliases[short_label]
    if package_name and package_name in aliases:
        return aliases[package_name]
    if crate_name and crate_name in aliases:
        return aliases[crate_name]
    if extern_name:
        return extern_name
    return crate_name

def _rust_dep_args(deps, aliases):
    args = []
    for dep in deps:
        crate_name = _rust_dep_crate_name(dep, aliases)
        rlib = dep.get("rlib")
        proc_macro = dep.get("proc_macro")
        # On windows proc-macros are passed through _rust_inline_proc_macro_extern_args
        # so the dependent crate gets a uniform `--extern name=path` for every
        # proc-macro it can reach transitively. Routing them here too would
        # double the entry and confuse rustc.
        artifact = rlib or (None if host_os() == "windows" else proc_macro)
        if crate_name and artifact:
            args.extend(["--extern", crate_name + "=" + artifact])
    return args

def _rust_metadata_deps(deps):
    result = []
    for dep in deps:
        if dep.get("rlib"):
            dep = dict(dep)
            dep["rlib"] = dep.get("rmeta") or dep["rlib"]
            dep["transitive_rlibs"] = dep.get("transitive_metadata") or dep.get("transitive_rlibs") or []
        elif dep.get("proc_macro"):
            # The host archives are already linked into the macro dylib.
            dep = dict(dep)
            dep["transitive_rlibs"] = []
        result.append(dep)
    return result

def _rust_search_dir_args(artifacts):
    dirs = []
    for artifact in artifacts:
        directory = _parent_dir(artifact)
        if directory:
            dirs.append(directory)
    args = []
    for directory in _unique(dirs):
        args.extend(["-L", "dependency=" + directory])
    return args

def _rust_rlib_search_artifacts(deps):
    artifacts = []
    for dep in _rust_rlib_deps(deps):
        rlib = dep.get("rlib")
        if rlib:
            artifacts.append(rlib)
        artifacts.extend(_transitive_list(dep.get("transitive_rlibs")))
    return _unique(artifacts)

def _rust_proc_macro_search_artifacts(deps):
    artifacts = []
    for dep in deps:
        for staged in dep.get("transitive_proc_macro_search") or []:
            artifacts.append(staged)
    return _unique(artifacts)

def _rust_proc_macro_search_path_args(deps):
    # rustc only matches a Windows proc-macro dylib through a search directory
    # that holds the dynamic library by itself, away from the sibling import
    # library rustc emits next to it. Each proc-macro is staged once, next to
    # where it is built, into a dedicated directory the dependents point at;
    # rlibs resolve fine from their original directories.
    artifacts = _rust_proc_macro_search_artifacts(deps)
    if not artifacts:
        return ([], [])
    dirs = []
    for artifact in artifacts:
        directory = _parent_dir(artifact)
        if directory:
            dirs.append(directory)
    args = []
    for directory in _unique(dirs):
        args.extend(["-L", "dependency=" + directory])
    return (args, artifacts)

def _rust_search_paths_and_inputs(deps, aliases):
    inputs = []
    search = {}
    for dep in deps:
        rlib = dep.get("rlib")
        macro = dep.get("proc_macro")
        direct = (rlib or macro) if _rust_dep_crate_name(dep, aliases) else None
        # --extern names the direct file. Keep its directory if another
        # dependency also needs to find that file through its metadata.
        for path in [rlib, macro] + _transitive_list(dep.get("transitive_rlibs")) + (dep.get("transitive_proc_macros") or []):
            if path:
                inputs.append(path)
                if path != direct:
                    search[path] = True
    inputs = _unique(inputs)
    if host_os() != "windows":
        return (_rust_search_dir_args([path for path in inputs if path in search]), inputs)
    # On windows, the rustc-emitted proc-macro dylib shares its output
    # directory with MSVC sibling files (.dll.lib, .dll.exp, .pdb,
    # incremental data). Pointing `-L dependency=` at that directory exposes
    # those siblings to rustc's metadata locator, which finds matching
    # filenames and rejects them in a way that surfaces as a generic E0463 on
    # the consuming crate rather than a structured "Rejecting via X" trace.
    # Stage every reachable proc-macro into a dedicated directory containing
    # only the dylib, and point search there. Rlibs do not have this problem
    # and resolve fine from their original output directories.
    proc_macro_args, staged = _rust_proc_macro_search_path_args(deps)
    return (_rust_search_dir_args(_rust_rlib_search_artifacts(deps)) + proc_macro_args, inputs + staged)

def _rust_stage_proc_macro_for_search(ctx, output):
    search_dir = declare_output(_rust_declared_output(ctx, "proc-macro-search"))
    prepare_path(search_dir, kind = "remove", identifier = _rust_action_identifier(ctx, "proc-macro-search-clean"))
    prepare_path(search_dir, kind = "directory", identifier = _rust_action_identifier(ctx, "proc-macro-search-prepare"))
    staged = search_dir + "/" + _basename(output)
    copy_path(
        output,
        staged,
        inputs = [output],
        identifier = _rust_action_identifier(ctx, "proc-macro-search:" + _basename(output)),
        source_files = _action_source_files([output]),
    )
    return staged

def _rust_inline_proc_macro_extern_args(deps, aliases):
    # Pass every proc-macro this crate can reach as an explicit `--extern`.
    # On windows, rustc does not reliably discover a proc-macro re-exported
    # through a dependency (for example serde's Deserialize from serde_derive)
    # via `-L dependency` search alone, so we route every reachable proc-macro
    # to rustc by name and path directly.
    if host_os() != "windows":
        return []
    args = []
    seen = {}
    direct_proc_macro_aliases = {}
    for dep in deps:
        proc_macro = dep.get("proc_macro")
        crate_name = _rust_dep_crate_name(dep, aliases)
        original_name = dep.get("crate_name") or crate_name
        if proc_macro and crate_name and original_name:
            direct_proc_macro_aliases[original_name] = crate_name
    for dep in deps:
        for extern in dep.get("transitive_proc_macro_externs") or []:
            parts = _split_once(extern, "=")
            if len(parts) != 2:
                continue
            name = parts[0]
            name = direct_proc_macro_aliases.get(name) or name
            if name in seen:
                continue
            seen[name] = True
            args.extend(["--extern", name + "=" + _rust_response_path_arg(parts[1])])
    for dep in deps:
        crate_name = _rust_dep_crate_name(dep, aliases)
        proc_macro = dep.get("proc_macro")
        if crate_name and proc_macro and crate_name not in seen:
            seen[crate_name] = True
            args.extend(["--extern", crate_name + "=" + _rust_response_path_arg(proc_macro)])
    return args

def _rust_proc_macro_dirs(deps):
    dirs = []
    for dep in deps:
        proc_macro = dep.get("proc_macro")
        if proc_macro:
            directory = _parent_dir(proc_macro)
            if directory:
                dirs.append(execution_path(directory))
        for transitive in dep.get("transitive_proc_macros") or []:
            directory = _parent_dir(transitive)
            if directory:
                dirs.append(execution_path(directory))
    return _unique(dirs)

def _rust_add_windows_proc_macro_path(env, deps):
    if host_os() != "windows":
        return
    # Windows loads proc-macro dynamic libraries at compile time, including
    # their sibling dynamic library dependencies, so rustc needs their output
    # directories on PATH.
    path = _rust_path_separator().join(_rust_proc_macro_dirs(deps))
    if path:
        env["PATH"] = _rust_merge_paths(path, env.get("PATH") or "")

def _rust_builtin_extern_args(crate_type):
    if crate_type == "proc-macro":
        return ["--extern", "proc_macro"]
    return []

# A Cargo build script is an ordinary host program and may shell out to a
# build tool that is not part of the Rust toolchain. Resolving the declared
# names during graph loading keeps that dependency visible, and hashing each
# resolved tool puts its contents in the action identity: upgrading a tool in
# place leaves its path unchanged, so a path alone would let a build script's
# cached output survive a change in what produced it.
def _rust_build_script_tool_paths(ctx):
    resolved = []
    for name in _rust_attr(ctx, "build_script_tools", []):
        path = _version_manager_tool(name, host_which_optional(name))
        if path:
            resolved.append(path)
    return _unique(resolved)

def _rust_build_script_tool_identity(tool_paths):
    if not tool_paths:
        return ""
    parts = []
    for path in tool_paths:
        parts.append(portable_tool_path(path))
        parts.append(host_file_sha256(path))
    return "\x00tools\x00" + "\x00".join(parts)

# The value of the last `-C <name>=<value>` codegen flag, or "" when none sets
# it. rustc accepts `-C name=value`, `-Cname=value`, `--codegen name=value`
# and `--codegen=name=value`, underscore aliases, bare boolean options and
# `-O` for `opt-level=3`. A later flag overrides an earlier one.
def _rust_codegen_flag(flags, name):
    value = ""
    index = 0
    for _ in range(len(flags) + 1):
        if index >= len(flags):
            break
        flag = flags[index]
        option = ""
        if flag in ("-C", "--codegen"):
            if index + 1 < len(flags):
                option = flags[index + 1]
            index += 2
        else:
            if flag == "-O":
                option = "opt-level=3"
            elif flag.startswith("-C"):
                option = flag[len("-C"):]
            elif flag.startswith("--codegen="):
                option = flag[len("--codegen="):]
            index += 1
        parts = option.removeprefix("=").strip().split("=", 1)
        if parts[0].replace("_", "-") == name:
            value = parts[1] if len(parts) == 2 else "yes"
    return value

# Cargo tells a build script how the package itself is compiled, and the `cc`
# crate compiles C sources with that optimization level and debug info, so a
# crate built with `-C opt-level=3` must not hand its build script `OPT_LEVEL=0`:
# BLAKE3's NEON code compiled at -O0 hashes an order of magnitude slower.
# `DEBUG` follows an explicit `-C debuginfo` only, since Cargo sets it
# independently of the optimization level. `PROFILE` follows Cargo profile
# inheritance, which rustc flags can't express, so it keeps the dev default.
def _rust_crate_debug_assertions(ctx):
    flags = _rust_codegen_flags(ctx)
    value = _rust_codegen_flag(flags, "debug-assertions")
    if value:
        return value in ("y", "yes", "on", "true")
    return _rust_codegen_flag(flags, "opt-level") in ("", "0")

def _rust_build_script_profile_env(ctx):
    flags = _rust_codegen_flags(ctx)
    debuginfo = _rust_codegen_flag(flags, "debuginfo")
    return {
        "DEBUG": "false" if debuginfo in ("0", "none", "false", "n", "no", "off") else "true",
        "OPT_LEVEL": _rust_codegen_flag(flags, "opt-level") or "0",
        "PROFILE": "release" if "release" in _configuration_tokens(ctx, []) else "debug",
    }

# Cargo hands a build script its job count as `NUM_JOBS`, and the `cc`,
# `cmake`, and `autotools` crates run that many native compiles at once. Only a
# script built with one of them gets more than one job, and its run action
# reserves the same number of CPU slots so the scheduler does not oversubscribe
# the host. Every other script stays at one slot. A fixed count keeps the
# action identity the same on every machine that shares a cache.
_RUST_NATIVE_BUILD_PACKAGES = ["cc", "cmake", "autotools"]

def _rust_build_script_compiles_native(ctx):
    return any([dep.get("package_name") in _RUST_NATIVE_BUILD_PACKAGES for dep in _rust_build_deps(ctx)])

def _rust_build_script_jobs(ctx):
    jobs = _rust_attr(ctx, "build_script_jobs", 4)
    if jobs < 1:
        fail(ctx["label"]["id"] + ": build_script_jobs must be positive")
    return jobs if _rust_build_script_compiles_native(ctx) else 1

def _rust_native_prefix_map_supported(compiler, language):
    if not compiler:
        return False
    output = host_cached_command([compiler, "-ffile-prefix-map=a=b", "-E", "-x", language, "/dev/null"], inputs = [], cwd = "/", check = False, merge_stderr = True)
    return output.lstrip().startswith("#")

# Releases of `cc` that predate Cargo's trim-paths contract compile the
# checkout path into native objects. They do read flag variables that carry
# the target triple, which a `make` or `configure` run by the script does not,
# so the same remapping reaches them there. A script that sets compiler flags
# of its own, or that compiles for another target, keeps them as they are.
def _rust_native_prefix_map_env(ctx, env):
    target = env["TARGET"]
    if host_os() == "windows" or target != env["HOST"] or not _rust_build_script_compiles_native(ctx):
        return {}
    remap = {}
    suffix = target.replace("-", "_")
    for name, language, compiler in [("CFLAGS", "c", env.get("CC")), ("CXXFLAGS", "c++", env.get("CXX") or _rust_which("c++", optional = True))]:
        if any([key in env for key in [name, "HOST_" + name, "TARGET_" + name, name + "_" + target, name + "_" + suffix]]):
            continue
        if _rust_native_prefix_map_supported(compiler, language):
            remap[name + "_" + suffix] = "-ffile-prefix-map=" + execution_path(".") + "=."
    return remap

def _rust_build_script_env(ctx, rustc, target, host_triple, out_dir, script_path, tool_paths = []):
    env = _rust_compile_env(ctx)
    _rust_merge_env_lower_precedence(env, _rust_c_tool_env(target or host_triple, host_triple))
    # The action identity holds each tool's digest.
    tool_path = portable_tool_path(_rust_tool_path(tool_paths)) if tool_paths else ""
    if tool_path:
        env["PATH"] = _rust_merge_paths(env.get("PATH") or "", tool_path)
    cfg = _rust_cfg_env(rustc, target)
    if _rust_crate_debug_assertions(ctx):
        cfg["CARGO_CFG_DEBUG_ASSERTIONS"] = ""
    elif "CARGO_CFG_DEBUG_ASSERTIONS" in cfg:
        cfg.pop("CARGO_CFG_DEBUG_ASSERTIONS")
    for key, value in cfg.items():
        if key not in env:
            env[key] = value
    for feature in _unique(_rust_attr(ctx, "features", []) + _rust_attr(ctx, "crate_features", [])):
        env["CARGO_FEATURE_" + _ascii_env_key(feature)] = "1"
    if not env.get("CARGO_MANIFEST_DIR"):
        env["CARGO_MANIFEST_DIR"] = _rust_execution_absolute(_parent_dir(script_path))
    for key, value in _rust_build_script_profile_env(ctx).items():
        if key not in env:
            env[key] = value
    env["HOST"] = host_triple
    if "NUM_JOBS" not in env:
        env["NUM_JOBS"] = str(_rust_build_script_jobs(ctx))
    env["OUT_DIR"] = execution_path(out_dir)
    env["RUSTC"] = _rust_execution_tool(rustc)
    env["RUSTDOC"] = _rust_execution_tool(rustc, "rustdoc")
    env["TARGET"] = target or host_triple
    # Cargo's trim-paths contract, which cc and similar helpers read to remap
    # native objects the way `_rust_remap_execution_root_args` remaps crates.
    if "CARGO_TRIM_PATHS_SCOPE" not in env and "CARGO_TRIM_PATHS_REMAP" not in env:
        env["CARGO_TRIM_PATHS_SCOPE"] = "all"
        env["CARGO_TRIM_PATHS_REMAP"] = execution_path(".") + "=."
        for key, value in _rust_native_prefix_map_env(ctx, env).items():
            env[key] = value
    if "CARGO_ENCODED_RUSTFLAGS" not in env:
        env["CARGO_ENCODED_RUSTFLAGS"] = _rust_encoded_rustflags(ctx)
    return env

def _rust_manifest_links(ctx):
    return _rust_env(ctx).get("CARGO_MANIFEST_LINKS") or ""

# Cargo's `envify`: uppercase, `-` becomes `_`, and every other character,
# such as `:` or `.`, stays in the variable name. Such names are not shell
# identifiers, so each `DEP_*` value collects in the positional parameters and
# reaches the build script through `env`.
def _cargo_envify(value):
    return value.upper().replace("-", "_")

def _rust_dep_metadata_key_shell(prefix):
    printf = _rust_which("printf")
    tr = _rust_which("tr")
    return """key=${{value%%=*}}
data=${{value#*=}}
if [ "$key" != "$value" ]; then
  key=$({printf} '%s' "$key" | {tr} '[:lower:]-' '[:upper:]_')
  set -- "$@" {prefix}"$key=$data"
fi
""".format(prefix = _shell_quote(prefix), printf = _shell_quote(printf), tr = _shell_quote(tr))

def _rust_dep_metadata_exports(deps):
    inputs = []
    snippets = []
    for dep in deps:
        links = dep.get("links")
        stdout = dep.get("build_script_stdout")
        if not links or not stdout:
            continue
        inputs.append(stdout)
        prefix = "DEP_" + _cargo_envify(links) + "_"
        snippets.append("""while IFS= read -r line; do
{root}  case "$line" in
    cargo:rustc-*|cargo::rustc-*|cargo:rerun-if-*|cargo::rerun-if-*|cargo:warning=*|cargo::warning=*|cargo:error=*|cargo::error=*) ;;
    cargo::metadata=*)
      value=${{line#cargo::metadata=}}
{metadata}
      ;;
    cargo:metadata=*)
      value=${{line#cargo:metadata=}}
{metadata}
      ;;
    cargo::*)
      value=${{line#cargo::}}
{metadata}
      ;;
    cargo:*)
      value=${{line#cargo:}}
{metadata}
      ;;
  esac
done < {stdout}
""".format(metadata = _rust_dep_metadata_key_shell(prefix), stdout = _shell_quote(execution_path(stdout)), root = _rust_build_script_line_root()))
    return ("\n".join(snippets), _unique(inputs))

_RUST_BUILD_SCRIPT_ROOT = "@STRUO_EXECUTION_ROOT@"

# Where a run leaves the script's `rerun-if` lines for its own depfile.
# Dependents never read them, and they can name the checkout, such as a
# worktree's Git directory, so they stay out of the output dependents key on.
def _rust_build_script_reruns(stdout):
    return stdout if host_os() == "windows" else stdout + ".rerun-if"

# Build scripts print absolute paths, such as `OUT_DIR` in
# `rustc-link-search`, which would make every consumer's key name the
# checkout. The stored output spells the execution root as a placeholder, as
# rules_rust does with `${pwd}`, and each reader puts back the root it runs in.
def _rust_build_script_output_pipeline(runner, status, stdout, metadata_env = False):
    runner_exec = _shell_quote(execution_path(runner))
    if metadata_env:
        runner_exec = _shell_quote(_rust_which("env")) + " \"$@\" " + runner_exec
    printf = _shell_quote(_rust_which("printf"))
    tee = _shell_quote(_rust_which("tee"))
    status_abs = _shell_quote(status)
    stdout_abs = _shell_quote(execution_path(stdout))
    status_capture = "{ " + runner_exec + " 2>&1; " + printf + " '%s' \"$?\" > " + status_abs + "; }"
    if host_os() == "windows":
        return status_capture + " | " + tee + " " + stdout_abs
    # The log keeps every line with real paths. The stored copy, which
    # consumers key on, keeps only the Cargo directives readers use, as
    # rules_rust keeps only the flags it parses, so a parallel `make` log or
    # compiler warnings that interleave differently on each run change no key. It names the placeholder only
    # where the root ends a path component, as action keys do.
    program = """BEGIN { root = ENVIRON["STRUO_ROOT"]; n = length(root); file = ENVIRON["STRUO_STDOUT"]; reruns = ENVIRON["STRUO_RERUNS"]; printf "" > file; printf "" > reruns }
{
  print; fflush()
  if ($0 !~ /^cargo:/ || $0 ~ /^cargo::?warning=/) next
  line = $0; out = ""
  while (n > 0 && (i = index(line, root)) > 0) {
    next_char = substr(line, i + n, 1)
    out = out substr(line, 1, i - 1) (next_char == "" || next_char ~ /[\\\\\\/"':;=, \t]/ ? "MARKER" : root)
    line = substr(line, i + n)
  }
  if ($0 ~ /^cargo::?rerun-if-/) print out line > reruns
  else print out line > file
}""".replace("MARKER", _RUST_BUILD_SCRIPT_ROOT)
    return (
        status_capture + " | STRUO_ROOT=" + _shell_quote(execution_path(".")) +
        " STRUO_STDOUT=" + stdout_abs + " STRUO_RERUNS=" + _shell_quote(execution_path(_rust_build_script_reruns(stdout))) + " " + _shell_quote(_rust_which("awk")) + " " + _shell_quote(program)
    )

# Shell that restores the execution root in `$line`, read from a build
# script's stored output.
def _rust_build_script_line_root():
    marker = _RUST_BUILD_SCRIPT_ROOT
    return """  case "$line" in
    *{marker}*)
      struo_rest=$line
      line=
      while :; do
        case "$struo_rest" in
          *{marker}*) line="$line${{struo_rest%%{marker}*}}"{root}; struo_rest=${{struo_rest#*{marker}}} ;;
          *) line="$line$struo_rest"; break ;;
        esac
      done
      ;;
  esac
""".format(marker = marker, root = _shell_quote(execution_path(".")))

# The literal directory or file a glob names before its first wildcard.
def _rust_glob_root(pattern):
    for index in range(len(pattern)):
        if pattern[index] in "*?[":
            return _trim_trailing_slash(_parent_dir(pattern[:index + 1]))
    return _trim_trailing_slash(pattern)

# The files a build script reruns on, written as a depfile for the run
# action's input discovery. A script that prints neither `rerun-if-changed`
# nor `rerun-if-env-changed` writes none, which leaves its whole package as
# the dependency, as Cargo does.
def _rust_build_script_depfile(reruns, manifest_dir, depfile):
    return """struo_rerun=no
struo_deps=
if [ "$code" = 0 ]; then
  while IFS= read -r line; do
{root}    case "$line" in
      cargo:rerun-if-changed=*) struo_path=${{line#cargo:rerun-if-changed=}} ;;
      cargo::rerun-if-changed=*) struo_path=${{line#cargo::rerun-if-changed=}} ;;
      cargo:rerun-if-env-changed=*|cargo::rerun-if-env-changed=*) struo_rerun=yes; continue ;;
      *) continue ;;
    esac
    struo_rerun=yes
    case "$struo_path" in {absolute}) ;; *) struo_path={package_dir}/$struo_path ;; esac
    struo_escaped=
    while :; do
      case "$struo_path" in
        *" "*) struo_escaped="$struo_escaped${{struo_path%% *}}\\ "; struo_path=${{struo_path#* }} ;;
        *) struo_escaped="$struo_escaped$struo_path"; break ;;
      esac
    done
    struo_deps="$struo_deps $struo_escaped"
  done < {reruns}
  if [ "$struo_rerun" = yes ]; then
    printf '%s\\n' "build-script:$struo_deps" > {depfile}
  fi
fi""".format(
        absolute = "/*|[A-Za-z]:*" if host_os() == "windows" else "/*",
        package_dir = _shell_quote(manifest_dir),
        reruns = _shell_quote(execution_path(reruns)),
        depfile = _shell_quote(execution_path(depfile)),
        root = _rust_build_script_line_root(),
    )

# Input discovery for a Rust action whose command names what it read in
# `depfile`: the package sources leave the cache key, and the reused result is
# the one whose recorded reads are unchanged. Struo's own outputs stay keyed.
#
# A crate built from sources Struo copied has no candidates, but its depfile
# still says which environment values it read, so a result whose output names
# this checkout is not restored in another one.
def _rust_input_discovery(depfile, record, candidates, environment_only = False):
    candidates = [path for path in _unique(candidates) if not path.startswith(".struo/")]
    if not candidates and not environment_only:
        return None
    return {"depfile": depfile, "record": record, "candidates": candidates}

def _rust_build_script_run_shell(runner, stdout, run_env, metadata_exports, after_run = ""):
    status = run_env["OUT_DIR"] + "/.struo-build-script-status"
    status_abs = _shell_quote(status)
    lines = [
        "if [ -z \"${CARGO_MAKEFLAGS:-}\" ] && [ -n \"${MAKEFLAGS:-}\" ]; then export CARGO_MAKEFLAGS=\"$MAKEFLAGS\"; fi",
        "cd " + _shell_quote(run_env["CARGO_MANIFEST_DIR"]),
    ]
    if metadata_exports:
        # `env` reads any word with `=` as an assignment, so a runner path that
        # contains one would print the environment instead of running the
        # script. The execution root is only known here, at run time.
        runner_path = _shell_quote(execution_path(runner))
        lines.extend([
            "case " + runner_path + " in *=*) " + _shell_quote(_rust_which("printf")) +
            " 'struo: cannot pass Cargo links metadata to the build script at %s: its path contains \"=\"; move the workspace to a path without \"=\"\\n' " +
            runner_path + " >&2; exit 1 ;; esac",
            "set --",
            metadata_exports,
        ])
    lines.extend([
        _rust_build_script_output_pipeline(runner, status, stdout, bool(metadata_exports)),
        "code=$(" + _shell_quote(_rust_which("cat")) + " " + status_abs + ")",
    ])
    if after_run:
        lines.append(after_run)
    lines.append("exit \"$code\"")
    return "\n".join(lines)

# `owner` is the context of the crate that runs the script. Its label names
# the compiled script and its logical history, so the script compiles to the
# same bytes, and keeps its history, wherever it is declared.
def _rust_build_script_compile(ctx, rustc, identity, target, host_triple, edition, dep_args, dep_inputs, deps, feature_flags, source_inputs, build_script_inputs, owner):
    script_path = _package_relative(ctx, _rust_attr(ctx, "build_script", ""))
    runner = declare_output(_rust_declared_output(ctx, "build-script" + _rust_output_extension("bin", "")))
    linker_args, linker_identity = _rust_linker(ctx, "bin", "", host_triple)
    flags = _rust_codegen_flags(ctx)
    debug_assertions = _rust_codegen_flag(flags, "debug-assertions")
    if not debug_assertions:
        debug_assertions = "yes" if _rust_codegen_flag(flags, "opt-level") in ("", "0") else "no"
    compile_args = [
        "--crate-name", "build_script_build",
        "--crate-type", "bin",
        "--edition", edition,
        "-C", "metadata=" + _rust_metadata_suffix(owner) + "_BUILD",
        "-C", "debug-assertions=" + debug_assertions,
        "-o", runner,
        "--emit=link,dep-info=" + runner + ".d",
    ]
    compile_args.extend(feature_flags)
    compile_args.extend(_rust_cap_lints(ctx))
    compile_args.extend(dep_args)
    compile_args.extend(linker_args)
    compile_args.extend(_rust_attr(ctx, "_cargo_build_script_flags", []))
    compile_args.append(script_path)
    compile_argv = (
        [_rust_execution_tool(rustc)] +
        _rust_remap_execution_root_args() +
        _rust_inline_proc_macro_extern_args(deps, _rust_aliases(ctx)) +
        _rust_response_file_args(ctx, compile_args, "build-script-rustc.rsp")
    )
    dependency_build_outputs = _rust_dep_build_script_outputs(deps)
    dependency_build_inputs = _rust_dep_build_script_native_inputs(deps)
    build_script_compile_env = _rust_compile_action_env(ctx, host_triple, host_triple)
    _rust_add_rustc_runtime_env(build_script_compile_env, rustc, host_triple)
    wrapped = _rustc_with_build_script_args(ctx, compile_argv, dependency_stdouts = dependency_build_outputs, wrapper_name = "build-script-rustc-wrapper.ps1", env = build_script_compile_env)
    compile_argv = wrapped[0]
    _rust_add_windows_proc_macro_path(build_script_compile_env, deps)
    run_action(
        display_name = "Compile Rust build script · " + owner["label"]["name"],
        resources = _rust_action_resources(),
        history = _rust_action_history(owner, "build-script.compile", target or host_triple),
        presentation = _rust_action_metadata(ctx, host_triple, "build-tool"),
        source_files = _action_source_files([script_path]),
        argv = compile_argv,
        inputs = _unique([script_path] + source_inputs + build_script_inputs + dep_inputs + dependency_build_outputs + dependency_build_inputs + wrapped[1] + _rust_extra_inputs(ctx)),
        outputs = [runner],
        input_discovery = _rust_input_discovery(runner + ".d", runner + ".struo-inputs", [script_path] + source_inputs + build_script_inputs + _rust_extra_inputs(ctx), environment_only = True),
        env = build_script_compile_env,
        toolchain_identity = identity + linker_identity + "\x00build-script",
        identifier = _rust_action_identifier(ctx, "build-script-rustc"),
    )
    return runner

# A crate whose `build_script_deps` names a `rust_build_script` target takes
# the script's output from it; otherwise it compiles and runs the script
# itself, with the links metadata of all its dependencies.
def _rust_build_script(ctx, rustc, identity, target, host_triple, edition, dep_args, dep_inputs, deps, metadata_deps, feature_flags, source_inputs, build_script_inputs, compiled = None):
    build_script = _rust_attr(ctx, "build_script", "")
    if not build_script:
        return (None, [], {}, None)
    if compiled:
        out_dir = compiled["out_dir"]
        stdout = compiled["build_script_stdout"]
    else:
        runner = _rust_build_script_compile(ctx, rustc, identity, target, host_triple, edition, dep_args, dep_inputs, deps, feature_flags, source_inputs, build_script_inputs, ctx)
        metadata_exports, metadata_inputs = _rust_dep_metadata_exports(metadata_deps)
        metadata_inputs = _unique(metadata_inputs + _rust_dep_build_script_native_inputs(metadata_deps))
        out_dir, stdout = _rust_build_script_run(ctx, rustc, identity, target, host_triple, runner, metadata_exports, metadata_inputs, source_inputs, build_script_inputs, ctx)
    compile_env = _rust_compile_action_env(ctx, target, host_triple)
    compile_env["OUT_DIR"] = execution_path(out_dir)
    return (out_dir, [out_dir, stdout], compile_env, stdout)

def _rust_build_script_run(ctx, rustc, identity, target, host_triple, runner, metadata_exports, metadata_inputs, source_inputs, build_script_inputs, owner):
    script_path = _package_relative(ctx, _rust_attr(ctx, "build_script", ""))
    out_dir = declare_output(_rust_declared_output(ctx, "build"))
    stdout = declare_output(_rust_declared_output(ctx, "build-script.stdout"))
    tool_paths = _rust_build_script_tool_paths(ctx)
    run_env = _rust_build_script_env(ctx, rustc, target, host_triple, out_dir, script_path, tool_paths)
    bindings = _rust_attr(ctx, "_build_script_artifacts", {})
    artifact_inputs = []
    if bindings:
        helpers = [_rust_which(name) for name in ["printf", "awk", "cat"] + (["env", "tr"] if metadata_exports else [])]
        helpers.extend(tool_paths)
        for key in ["CC", "AR", "RANLIB", "PKG_CONFIG"]:
            path = run_env.get(key) or ""
            if path.startswith("/") and host_file_exists(path):
                helpers.append(path)
        helpers.extend([_rust_bound_tool(rustc, name) for name in ["rustc", "rustdoc"]])
        search = [_parent_dir(path) for path in tool_paths]
        if host_env("STRUO_BOOTSTRAP_ENVIRONMENT"):
            helpers.extend(_rust_distribution_dirs())
        elif host_os() == "linux" and (run_env.get("CC") or "").startswith("/"):
            helpers.extend(_c_compiler_runtime_dirs(run_env["CC"]))
            # The compiler finds its assembler and linker on the search path.
            for name in ["as", "ld"]:
                path = _rust_which(name, optional = True)
                if path:
                    helpers.append(path)
                    search.append(_parent_dir(path))
        for path in _rustc_libraries(rustc):
            helpers.append(execution_tool(path, resolve = ["rustc", "--print", "sysroot"], suffix = "lib/" + path.split("/")[-1]))
        artifact_inputs = _artifact_tool_inputs(ctx, bindings, run_env, _unique(helpers))
        if search:
            run_env["PATH"] = ":".join(_unique(search))
    run_depfile = stdout + ".d"
    run_script = _rust_build_script_run_shell(runner, stdout, run_env, metadata_exports, _rust_build_script_depfile(_rust_build_script_reruns(stdout), run_env["CARGO_MANIFEST_DIR"], run_depfile))
    if bindings and host_os() == "linux":
        run_script = 'export LD_LIBRARY_PATH="${RUSTC%/*}/../lib"\n' + run_script
    # Cargo's default: a build script that prints no `rerun-if` directive
    # depends on every file in its package. One that does depends on the paths
    # it names, which the depfile reports and each cached result records, so
    # an edit elsewhere in the package keeps the hit and an edit to a named
    # path outside it misses. A sandboxed or remote run keys the whole package
    # plus `build_script_data`, since only those are staged for it.
    run_action(
        display_name = "Run Rust build script · " + owner["label"]["name"],
        resources = _rust_build_script_resources(ctx),
        history = _rust_action_history(owner, "build-script.run", target or host_triple),
        presentation = _action_metadata(package = _rust_action_metadata(ctx, "")["package"], context = [_action_context("cargo.build_target", target or host_triple)]),
        source_files = _action_source_files(_unique([runner] + metadata_inputs + source_inputs + build_script_inputs + _rust_extra_inputs(ctx))),
        argv = [_rust_which("sh"), "-c", run_script],
        inputs = _unique([runner] + metadata_inputs + source_inputs + build_script_inputs + _rust_extra_inputs(ctx) + artifact_inputs),
        # The status file is already part of `out_dir`. Declaring it as well
        # would make every unchanged build restore the whole directory.
        outputs = [out_dir, stdout],
        input_discovery = _rust_input_discovery(run_depfile, stdout + ".struo-inputs", source_inputs + build_script_inputs + _rust_extra_inputs(ctx)),
        # Emptying the output directory belongs to the script's own setup, not
        # to a step before it. Declared as separate actions, the wipe ran even
        # when the script's result was already cached, and the cache hit then
        # had to write the directory back out again. Every package with a build
        # script paid that on every build, and no such target could report a
        # cache hit. As command setup these only run when the command does, so
        # an unchanged build script leaves its output where it is.
        clean_paths = [out_dir],
        create_dirs = [out_dir],
        env = run_env,
        toolchain_identity = identity + "\x00build-script-run" + _rust_build_script_tool_identity(tool_paths),
        identifier = _rust_action_identifier(ctx, "build-script"),
    )
    return (out_dir, stdout)

def _rustc_unix_read_dependency_link_searches(stdout):
    return """while IFS= read -r line; do
{root}  case "$line" in
    cargo:rustc-link-search=*|cargo::rustc-link-search=*)
      value=${{line#cargo:rustc-link-search=}}
      value=${{value#cargo::rustc-link-search=}}
      case "$value" in
        */.struo/out/*) value={out_root}"/${{value#*/.struo/out/}}" ;;
      esac
      set -- "$@" -L "$value"
      ;;
  esac
done < {stdout}
""".format(stdout = _shell_quote(execution_path(stdout)), out_root = _shell_quote(execution_path(".struo/out")), root = _rust_build_script_line_root())

def _rustc_unix_read_own_build_script_args(stdout):
    return """while IFS= read -r line; do
{root}  case "$line" in
    cargo:rustc-cfg=*|cargo::rustc-cfg=*)
      value=${{line#cargo:rustc-cfg=}}
      value=${{value#cargo::rustc-cfg=}}
      set -- "$@" --cfg "$value"
      ;;
    cargo:rustc-check-cfg=*|cargo::rustc-check-cfg=*)
      value=${{line#cargo:rustc-check-cfg=}}
      value=${{value#cargo::rustc-check-cfg=}}
      set -- "$@" --check-cfg "$value"
      ;;
    cargo:rustc-env=*|cargo::rustc-env=*)
      value=${{line#cargo:rustc-env=}}
      value=${{value#cargo::rustc-env=}}
      export "$value"
      ;;
    cargo:rustc-link-arg=*|cargo::rustc-link-arg=*)
      value=${{line#cargo:rustc-link-arg=}}
      value=${{value#cargo::rustc-link-arg=}}
      set -- "$@" -C "link-arg=$value"
      ;;
    cargo:rustc-link-lib=*|cargo::rustc-link-lib=*)
      value=${{line#cargo:rustc-link-lib=}}
      value=${{value#cargo::rustc-link-lib=}}
      set -- "$@" -l "$value"
      ;;
    cargo:rustc-link-search=*|cargo::rustc-link-search=*)
      value=${{line#cargo:rustc-link-search=}}
      value=${{value#cargo::rustc-link-search=}}
      case "$value" in
        */.struo/out/*) value={out_root}"/${{value#*/.struo/out/}}" ;;
      esac
      set -- "$@" -L "$value"
      ;;
  esac
done < {stdout}
""".format(stdout = _shell_quote(execution_path(stdout)), out_root = _shell_quote(execution_path(".struo/out")), root = _rust_build_script_line_root())

# macOS removes every DYLD_* variable when it starts a SIP-protected program
# such as /bin/sh, so the wrapper sets them again before it runs rustc.
def _rustc_unix_dyld_exports(env):
    return "".join([
        "export " + key + "=" + _shell_quote(env[key]) + "\n"
        for key in sorted(env.keys())
        if key.startswith("DYLD_")
    ])

def _rustc_unix_build_script_args(argv, own_stdout, dependency_stdouts, env):
    snippets = [_rustc_unix_dyld_exports(env)]
    if own_stdout:
        snippets.append(_rustc_unix_read_own_build_script_args(own_stdout))
    for stdout in dependency_stdouts:
        snippets.append(_rustc_unix_read_dependency_link_searches(stdout))
    script = """set -eu
{snippets}exec "$@"
""".format(snippets = "".join(snippets))
    return [_rust_which("sh"), "-c", script, "struo-rustc"] + argv

def _rustc_windows_stdout_array(stdouts):
    if not stdouts:
        return "@()"
    return "@(" + ", ".join([_powershell_quote(stdout) for stdout in stdouts]) + ")"

def _rustc_windows_build_script_args(ctx, argv, own_stdout, dependency_stdouts, wrapper_name):
    wrapper = declare_output(_rust_declared_output(ctx, wrapper_name))
    own_stdout_value = _powershell_quote(own_stdout) if own_stdout else "$null"
    dependency_stdout_array = _rustc_windows_stdout_array(dependency_stdouts)
    script = """$ErrorActionPreference = 'Stop'
$rustcArgs = New-Object 'System.Collections.Generic.List[string]'
foreach ($arg in $args) {
  [void]$rustcArgs.Add($arg)
}
$dynamicRustcArgs = New-Object 'System.Collections.Generic.List[string]'

function Get-DirectiveValue($line, $name) {
  $oldPrefix = 'cargo:' + $name + '='
  if ($line.StartsWith($oldPrefix)) {
    return $line.Substring($oldPrefix.Length)
  }
  $newPrefix = 'cargo::' + $name + '='
  if ($line.StartsWith($newPrefix)) {
    return $line.Substring($newPrefix.Length)
  }
  return $null
}

function Add-LinkSearchDirectives($path) {
  foreach ($line in [System.IO.File]::ReadLines($path)) {
    $value = Get-DirectiveValue $line 'rustc-link-search'
    if ($null -ne $value) {
      [void]$dynamicRustcArgs.Add('-L')
      [void]$dynamicRustcArgs.Add($value)
      continue
    }
  }
}

function Add-OwnBuildScriptDirectives($path) {
  foreach ($line in [System.IO.File]::ReadLines($path)) {
    $value = Get-DirectiveValue $line 'rustc-cfg'
    if ($null -ne $value) {
      [void]$dynamicRustcArgs.Add('--cfg')
      [void]$dynamicRustcArgs.Add($value)
      continue
    }
    $value = Get-DirectiveValue $line 'rustc-check-cfg'
    if ($null -ne $value) {
      [void]$dynamicRustcArgs.Add('--check-cfg')
      [void]$dynamicRustcArgs.Add($value)
      continue
    }
    $value = Get-DirectiveValue $line 'rustc-env'
    if ($null -ne $value) {
      $equals = $value.IndexOf('=')
      if ($equals -ge 0) {
        $name = $value.Substring(0, $equals)
        $envValue = $value.Substring($equals + 1)
        [System.Environment]::SetEnvironmentVariable($name, $envValue, 'Process')
      }
      continue
    }
    $value = Get-DirectiveValue $line 'rustc-link-arg'
    if ($null -ne $value) {
      [void]$dynamicRustcArgs.Add('-C')
      [void]$dynamicRustcArgs.Add("link-arg=$value")
      continue
    }
    $value = Get-DirectiveValue $line 'rustc-link-lib'
    if ($null -ne $value) {
      [void]$dynamicRustcArgs.Add('-l')
      [void]$dynamicRustcArgs.Add($value)
      continue
    }
    $value = Get-DirectiveValue $line 'rustc-link-search'
    if ($null -ne $value) {
      [void]$dynamicRustcArgs.Add('-L')
      [void]$dynamicRustcArgs.Add($value)
      continue
    }
  }
}

$ownBuildScriptStdout = """ + own_stdout_value + """
if ($null -ne $ownBuildScriptStdout) {
  Add-OwnBuildScriptDirectives $ownBuildScriptStdout
}
foreach ($dependencyBuildScriptStdout in """ + dependency_stdout_array + """) {
  Add-LinkSearchDirectives $dependencyBuildScriptStdout
}

if ($rustcArgs.Count -eq 0) {
  throw 'missing rustc argv'
}
$program = $rustcArgs[0]
$responseFile = $null
try {
  if ($dynamicRustcArgs.Count -gt 0) {
    $responseFile = [System.IO.Path]::Combine([System.IO.Path]::GetTempPath(), [System.IO.Path]::GetRandomFileName() + '.rsp')
    $encoding = New-Object System.Text.UTF8Encoding -ArgumentList $false
    [System.IO.File]::WriteAllLines($responseFile, $dynamicRustcArgs.ToArray(), $encoding)
    [void]$rustcArgs.Add("@$responseFile")
  }
  $rest = @()
  if ($rustcArgs.Count -gt 1) {
    $rest = $rustcArgs.GetRange(1, $rustcArgs.Count - 1).ToArray()
  }
  & $program @rest
  if ($global:LASTEXITCODE -ne $null) {
    exit $global:LASTEXITCODE
  }
  if (-not $?) {
    exit 1
  }
} finally {
  if ($null -ne $responseFile -and [System.IO.File]::Exists($responseFile)) {
    [System.IO.File]::Delete($responseFile)
  }
}
"""
    write_path(wrapper, script)
    return ([host_which("powershell"), "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File", wrapper] + argv, [wrapper])

def _rustc_with_build_script_args(ctx, argv, own_stdout = None, dependency_stdouts = [], wrapper_name = "rustc-build-script-wrapper.ps1", env = {}):
    if not own_stdout and not dependency_stdouts:
        return (argv, [])
    if host_os() == "windows":
        return _rustc_windows_build_script_args(ctx, argv, own_stdout, dependency_stdouts, wrapper_name)
    return (_rustc_unix_build_script_args(argv, own_stdout, dependency_stdouts, env), [])

def _rust_dep_build_script_outputs(deps):
    outputs = []
    for dep in _rust_rlib_deps(deps):
        for output in dep.get("transitive_build_script_outputs") or []:
            outputs.append(output)
        output = dep.get("build_script_stdout")
        if output:
            outputs.append(output)
    return _unique(outputs)

def _rust_dep_build_script_native_inputs(deps):
    inputs = []
    for dep in _rust_rlib_deps(deps):
        for input in dep.get("transitive_build_script_inputs") or []:
            inputs.append(input)
    return _unique(inputs)

def _rust_rlib_deps(deps):
    # Only crates compiled as rlibs contribute rlibs that downstream target
    # crates link against. Proc-macro dependencies carry a transitive rlib
    # closure built for the host (their own proc-macro toolchain deps); pulling
    # that in would put host-built copies of crates like proc-macro2 alongside
    # their target builds on the search path, so rustc on Windows finds two
    # identically named rlibs and fails to load the dependent crate.
    return [dep for dep in deps if dep.get("rlib")]

def _rust_android_abi_for_target(target):
    if "android" not in target:
        return ""
    if target.startswith("aarch64"):
        return "arm64-v8a"
    if target.startswith("armv7"):
        return "armeabi-v7a"
    if target.startswith("i686"):
        return "x86"
    if target.startswith("x86_64"):
        return "x86_64"
    return ""

def _rust_android_abi(ctx, target, crate_type):
    configured = _rust_attr(ctx, "android_abi", "")
    if configured:
        return configured
    if crate_type != "cdylib" and crate_type != "dylib":
        return ""
    abi = _rust_android_abi_for_target(target)
    if "android" in target and not abi:
        fail(ctx["label"]["id"] + ": set `android_abi`; Struo could not infer an Android Application Binary Interface from target `" + target + "`")
    return abi

def _rust_collect_android_native_libraries(deps, own):
    out = []
    out.extend(own)
    for dep in deps:
        out.extend(dep.get("transitive_android_native_libraries") or [])
        out.extend(dep.get("android_native_libraries") or [])
    return _unique_native_libraries(out)

def _rust_output_extension(crate_type, target):
    os_key = target or host_os()
    if crate_type == "rlib":
        return ".rlib"
    if crate_type == "staticlib":
        return ".lib" if "windows" in os_key else ".a"
    if crate_type == "cdylib" or crate_type == "dylib" or crate_type == "proc-macro":
        if os_key.startswith("wasm"):
            return ".wasm"
        if "windows" in os_key:
            return ".dll"
        if "apple" in os_key or "darwin" in os_key or os_key == "macos":
            return ".dylib"
        return ".so"
    if crate_type == "bin":
        return ".exe" if "windows" in os_key else ""
    return ""

def _rust_extra_filename(ctx, crate_type):
    if crate_type == "rlib" or crate_type == "proc-macro":
        return "-" + _rust_metadata_suffix(ctx)
    return ""

def _rust_extra_filename_args(ctx, crate_type):
    extra_filename = _rust_extra_filename(ctx, crate_type)
    if extra_filename:
        return ["-C", "extra-filename=" + extra_filename]
    return []

def _rust_effective_target(ctx, crate_type):
    if crate_type == "proc-macro":
        return ""
    return _rust_target(ctx)

def _rust_output_name(ctx, crate_type):
    crate_name = _rust_crate_name(ctx)
    target = _rust_effective_target(ctx, crate_type)
    if crate_type == "bin":
        return _rust_attr(ctx, "_binary_output_name", crate_name) + _rust_output_extension(crate_type, target)
    if crate_type == "rlib" or crate_type == "staticlib" or crate_type == "cdylib" or crate_type == "dylib" or crate_type == "proc-macro":
        os_key = target or host_os()
        wasm_dylib = os_key.startswith("wasm") and (crate_type == "cdylib" or crate_type == "dylib")
        prefix = "" if ("windows" in os_key and crate_type != "rlib") or wasm_dylib else "lib"
        return prefix + crate_name + _rust_extra_filename(ctx, crate_type) + _rust_output_extension(crate_type, target)
    return crate_name

def _rust_compile_output_name(ctx, crate_type, output_name):
    if crate_type == "rlib" or crate_type == "proc-macro":
        return _rust_output_name(ctx, crate_type)
    return output_name

def _rust_declared_output(ctx, name):
    prefix = ctx["attr"].get("_output_prefix") or ""
    return prefix + name

def _rust_output_args(crate_type, output):
    if crate_type == "rlib" or crate_type == "proc-macro":
        output_dir = _parent_dir(output)
        if not output_dir:
            output_dir = "."
        return ["--out-dir", output_dir]
    return ["-o", output]

# Unstable options rustc applies to an incremental session as it does to any
# other: they pick the trait solver, front-end parallelism, generic sharing or
# diagnostic detail. Every flag already enters the state's compatibility, so a
# changed value starts from new state. Options outside this list, such as the
# ones that steer the incremental session itself, keep the crate stateless.
_RUST_INCREMENTAL_UNSTABLE_OPTIONS = ["next-solver", "threads", "share-generics", "macro-backtrace", "track-diagnostics", "unstable-options"]

def _rust_incremental_unstable_options_known(flags):
    for index, flag in enumerate(flags):
        if flag == "-Z":
            option = flags[index + 1] if index + 1 < len(flags) else ""
        elif flag.startswith("-Z"):
            option = flag[2:]
        else:
            continue
        if option.split("=", 1)[0] not in _RUST_INCREMENTAL_UNSTABLE_OPTIONS:
            return False
    return True

def _rustc_release_version(identity):
    for line in identity.split("\n"):
        if line.startswith("release: "):
            release = line[len("release: "):].split("\x00", 1)[0].strip()
            base = release.split("-", 1)[0]
            parts = base.split(".")
            if len(parts) >= 2 and parts[0].isdigit() and parts[1].isdigit():
                is_nightly = "-nightly" in release or "-dev" in release
                return (int(parts[0], 10), int(parts[1], 10), is_nightly)
    return None

# Arguments that make the compiler use its state. It only reuses work it did
# for the same output paths, so they name the state's own link to the output
# directory. A later `--emit` replaces the path an earlier one gave.
def _rust_local_state_args(state, output, metadata):
    if not state:
        return []
    args = ["-C", "incremental=" + state["path"]]
    link = state.get("output_link")
    if link:
        prefix = len(_parent_dir(output))
        emit = "--emit=link=" + link + output[prefix:] + ",dep-info=" + link + output[prefix:] + ".d"
        if metadata:
            emit += ",metadata=" + link + metadata[prefix:]
        args.append(emit)
    return args

# Where the outputs go, or None when flags make the compiler write files that
# the link would not move. macOS programs refer to object files beside them, and
# an rpath is relative to the directory the link leads to.
def _rust_local_state_output_dir(flags, crate_type, output):
    if crate_type == "bin" and host_os() == "macos":
        return None
    for flag in flags:
        option = flag.removeprefix("--codegen").removeprefix("-C").strip().removeprefix("=")
        if option.split("=", 1)[0].strip() == "rpath":
            return None
        if "save-temps" in flag or "save_temps" in flag or flag.startswith("--emit") or flag.startswith("-o") or flag.startswith("--out-dir"):
            return None
    return _parent_dir(output) or None

# Compiler state for this crate, or None. The arguments that use it are kept
# apart from the shareable command, which must build the same program: nothing
# here may change what a crate can observe, such as the environment.
def _rust_local_state(ctx, crate_type, test, output, materialized_sources, rustc, identity, host_triple, target, args, env, deps, dependency_paths, compatibility_inputs):
    if not local_execution_state_enabled(optional = True):
        return None
    flags = _rust_codegen_flags(ctx)
    previous = ""
    for flag in flags:
        option = flag if previous in ("-C", "--codegen") else (flag[2:] if flag.startswith("-C") else (flag[len("--codegen="):] if flag.startswith("--codegen=") else ""))
        if option.removeprefix("=").split("=", 1)[0].strip().replace("_", "-") == "incremental" or flag.startswith("@"):
            if not local_execution_state_enabled():
                return None
            fail(ctx["label"]["id"] + ": unmanaged rustc incremental flags or opaque response files conflict with local execution state; remove -C incremental, -Cincremental, --codegen incremental or --codegen=incremental flags and configure [local_execution_state] instead")
        previous = flag
    if test or crate_type not in ("rlib", "bin") or materialized_sources or _rust_attr(ctx, "_cargo_source_root", "") or _rust_attr(ctx, "source", ""):
        return None
    if _rust_attr(ctx, "coverage", False) or not _rust_attr(ctx, "_cargo_local_state_supported", True):
        return None
    if _rust_codegen_backend(ctx) not in ("llvm", "forge") and not _rust_attr(ctx, "_cargo_host_tool", False):
        return None
    if "release" in _configuration_tokens(ctx, []):
        return None
    # Cargo keeps incremental state for a development profile at any
    # optimization level; only LTO makes it ineligible.
    if _rust_codegen_flag(flags, "lto") not in ("", "off", "no", "false", "n", "0"):
        return None
    if not _rust_incremental_unstable_options_known(flags):
        return None
    compiler = [identity, host_file_sha256(rustc)]
    for path in _rustc_libraries(rustc):
        compiler.append([path.split("/")[-1], host_file_sha256(path)])
    return local_execution_state(
        namespace = "rust.incremental.v2",
        key = [ctx["label"]["id"], crate_type, target or host_triple, _rust_attr(ctx, "_cargo_host_tool", False), "compile"],
        compatibility = content_sha256(_json_encode({
            "compiler": compiler,
            "host": host_triple,
            "target": target,
            "configuration": ctx.get("configuration"),
            "args": args,
            "env": env,
            "dependencies": [[dep.get("label_id"), dep.get("crate_name"), dep.get("package_name"), dep.get("version"), dep.get("source"), dep.get("target"), dep.get("crate_type")] for dep in deps],
            "dependency_paths": dependency_paths,
        })),
        estimated_growth_bytes = 64 * 1024 * 1024,
        compatibility_inputs = compatibility_inputs,
        # On errors in the source, rustc drops the session it was writing and
        # keeps the last complete one. A complete one records the sources rustc
        # read, so it stays right when they change meanwhile. Cargo relies on both.
        intact_exit_codes = [0, 1],
        output_dir = _rust_local_state_output_dir(flags, crate_type, output),
    )

def _rust_compiled_build_script(ctx):
    compiled = _rust_dependency_role(ctx, "build_script_deps")
    if not compiled:
        return None
    if len(compiled) != 1 or not _rust_attr(ctx, "build_script", ""):
        fail(ctx["label"]["id"] + ": `build_script_deps` takes one rust_build_script target compiled from this target's `build_script`")
    return compiled[0]

def _rust_build_script_impl(ctx):
    target = _rust_target(ctx)
    rustc, identity, host_triple = _rustc_toolchain(target)
    materialized_sources = _rust_materialized_cargo_sources(ctx)
    source_inputs = _rust_source_inputs(ctx, materialized_sources)
    build_script_inputs = materialized_sources if materialized_sources else _rust_build_script_inputs(ctx)
    build_deps = _rust_build_deps(ctx)
    aliases = _rust_aliases(ctx)
    dep_args = _rust_dep_args(build_deps, aliases)
    search_args, dep_inputs = _rust_search_paths_and_inputs(build_deps, aliases)
    dep_args.extend(search_args)
    label = ctx["label"]
    owner = dict(ctx, label = dict(label, name = label["name"].removesuffix(_RUST_BUILD_SCRIPT_SUFFIX), id = label["id"].removesuffix(_RUST_BUILD_SCRIPT_SUFFIX)))
    runner = _rust_build_script_compile(ctx, rustc, identity, target, host_triple, _rust_attr(ctx, "edition", "2021"), dep_args, dep_inputs, build_deps, _rust_feature_flags(ctx), source_inputs, build_script_inputs, owner)
    # Cargo runs a build script once it is compiled and the build scripts of
    # the dependencies that declare `links` have run, so their metadata can
    # reach it as DEP_* variables.
    linked = _rust_dependency_role(ctx, "links_deps")
    metadata_exports, metadata_inputs = _rust_dep_metadata_exports(linked)
    linked_inputs = _unique([path for dep in linked for path in dep["transitive_build_script_inputs"]])
    out_dir, stdout = _rust_build_script_run(ctx, rustc, identity, target, host_triple, runner, metadata_exports, _unique(metadata_inputs + linked_inputs), source_inputs, build_script_inputs, owner)
    return {
        "label_id": ctx["label"]["id"],
        "target_kind": "rust_build_script",
        "materialized_sources": materialized_sources,
        "links": _rust_manifest_links(ctx),
        "out_dir": out_dir,
        "build_script_stdout": stdout,
        "transitive_build_script_inputs": _unique([out_dir] + linked_inputs),
    }

def _rust_compile(ctx, crate_type, default_root, output_name, test = False, provider_kind = "rust_library"):
    _rust_reject_unsupported_attrs(ctx, _RUST_UNSUPPORTED_COMMON_ATTRS)
    target = _rust_effective_target(ctx, crate_type)
    rustc, identity, host_triple = _rustc_toolchain(target)
    crate_name = _rust_crate_name(ctx)
    edition = _rust_attr(ctx, "edition", "2021")
    crate_root = _rust_crate_root(ctx, default_root)
    compiled_build_script = _rust_compiled_build_script(ctx)
    materialized_sources = compiled_build_script["materialized_sources"] if compiled_build_script else _rust_materialized_cargo_sources(ctx)
    source_inputs = _rust_source_inputs(ctx, materialized_sources)
    build_script_inputs = materialized_sources if materialized_sources else _rust_build_script_inputs(ctx)
    srcs = _rust_sources(ctx, crate_root, materialized_sources)
    output = declare_output(_rust_declared_output(ctx, _rust_compile_output_name(ctx, crate_type, output_name)))
    aliases = _rust_aliases(ctx)
    deps = _rust_resolved_deps(ctx, include_dev = test)
    metadata_only_deps = crate_type == "rlib" and not test
    compile_deps = _rust_metadata_deps(deps) if metadata_only_deps else deps
    dep_args = _rust_dep_args(compile_deps, aliases)
    dep_search_args, dep_inputs = _rust_search_paths_and_inputs(compile_deps, aliases)
    build_deps = _rust_build_deps(ctx)
    build_dep_args = _rust_dep_args(build_deps, aliases)
    build_dep_search_args, build_dep_inputs = _rust_search_paths_and_inputs(build_deps, aliases)
    build_dep_args.extend(build_dep_search_args)
    feature_flags = _rust_feature_flags(ctx)
    build_out_dir, build_inputs, build_env, build_stdout = _rust_build_script(ctx, rustc, identity, target, host_triple, edition, build_dep_args, build_dep_inputs, build_deps, deps + build_deps, feature_flags, source_inputs, build_script_inputs, compiled_build_script)
    compile_env = build_env if build_env else _rust_compile_action_env(ctx, target, host_triple)
    _rust_add_rustc_runtime_env(compile_env, rustc, host_triple)
    _rust_add_windows_proc_macro_path(compile_env, deps)
    linker_args, linker_identity = _rust_linker(ctx, crate_type, target, host_triple)
    linker_script_args, linker_script_inputs = _rust_linker_script(ctx)
    rustc_args = [
        "--crate-name", crate_name,
        "--crate-type", crate_type,
        "--edition", edition,
        "-C", "metadata=" + _rust_metadata_suffix(ctx),
    ]
    if test:
        if _rust_attr(ctx, "use_libtest_harness", True):
            rustc_args.append("--test")
        else:
            rustc_args.extend(["--cfg", "test"])
    if _rust_attr(ctx, "coverage", False) or (test and _rust_coverage_per_test(ctx)):
        rustc_args.extend(["-C", "instrument-coverage", "-C", "link-dead-code"])
    rustc_args.extend(_rust_extra_filename_args(ctx, crate_type))
    rustc_args.extend(_rust_output_args(crate_type, output))
    outputs = [output]
    if crate_type == "bin" and (target or host_triple).endswith("-windows-msvc") and _rust_attr(ctx, "msvc_pdb", False):
        outputs.append(declare_output(_rust_declared_output(ctx, output_name.removesuffix(".exe") + ".pdb")))
    metadata = None
    ready_outputs = []
    diagnostic_flags = [flag for flag in _rust_user_flags(ctx) if flag.startswith("--error-format") or flag.startswith("--json") or flag.startswith("--color")]
    if crate_type == "rlib" and not test and host_os() != "windows" and not diagnostic_flags:
        metadata = declare_output(_rust_declared_output(ctx, "metadata/" + _basename(output)[:-5] + ".rmeta"))
        rustc_args.extend(["--error-format=json", "--json=artifacts"])
        ready_outputs = [{"path": metadata, "stream": "stderr", "event": {"$message_type": "artifact", "emit": "metadata"}, "rendered_field": "rendered"}]
    emit_path = execution_path if materialized_sources and host_os() != "windows" else lambda path: path
    rustc_args.append("--emit=link,dep-info=" + emit_path(output + ".d") + (",metadata=" + emit_path(metadata) if metadata else ""))
    rustc_args.extend(_rust_compile_target_args(target, host_triple))
    rustc_args.extend(_rust_proc_macro_codegen_args(crate_type))
    rustc_args.extend(feature_flags)
    rustc_args.extend(_cargo_implicit_strip_flags(ctx, deps))
    rustc_args.extend(_rust_codegen_flags(ctx))
    backend_args, backend_identity, jobs = _rust_codegen_configuration(ctx, rustc, crate_type, test, compile_env)
    rustc_args.extend(backend_args)
    rustc_args.extend(_rust_frontend_threads_args(ctx, identity, crate_name, compile_env, backend_args))
    identity += backend_identity
    rustc_args.extend(_rust_cap_lints(ctx))
    rustc_args.extend(_rust_builtin_extern_args(crate_type))
    rustc_args.extend(dep_args)
    rustc_args.extend(dep_search_args)
    rustc_args.extend(linker_args)
    rustc_args.extend(_rust_linker_flags(ctx))
    if crate_type != "rlib":
        rustc_args.extend(_rust_native_dep_link_args(deps))
    rustc_args.extend(linker_script_args)
    rustc_args.append(crate_root)
    dependency_build_outputs = _rust_dep_build_script_outputs(deps)
    # Keep native search directories for linking and for crates that may
    # bundle a static archive in their own rlib.
    needs_native = (
        not metadata_only_deps or build_stdout or
        any([dep.get("links") for dep in deps]) or
        any([flag.startswith("-l") for flag in _rust_user_flags(ctx)])
    )
    dependency_build_inputs = _rust_dep_build_script_native_inputs(deps) if needs_native else []
    local_state = _rust_local_state(ctx, crate_type, test, output, materialized_sources, rustc, identity + linker_identity, host_triple, target, _rust_inline_proc_macro_extern_args(deps, aliases) + rustc_args, compile_env, deps, dep_inputs + build_inputs + linker_script_inputs + dependency_build_outputs + dependency_build_inputs, _unique(([build_stdout] if build_stdout else []) + dependency_build_outputs))
    argv = (
        [_rust_execution_tool(rustc)] +
        _rust_remap_execution_root_args() +
        _rust_response_file_args(ctx, _rust_inline_proc_macro_extern_args(deps, aliases) + rustc_args, "rustc.rsp")
    )
    wrapped = _rustc_with_build_script_args(ctx, argv, build_stdout, dependency_build_outputs, env = compile_env)
    argv = wrapped[0]
    build_inputs.extend(wrapped[1])
    compile_cwd = None
    if materialized_sources and host_os() != "windows":
        argv = [_rust_materialized_cwd_arg(arg) for arg in argv]
        crate_manifest_dir = _rust_env(ctx).get("CARGO_MANIFEST_DIR") or _parent_dir(crate_root)
        compile_cwd = _rust_manifest_dir(ctx, crate_manifest_dir)
    run_action(
        display_name = "Compile Rust crate · " + ctx["label"]["name"],
        resources = _rust_action_resources(jobs),
        history = _rust_action_history(ctx, "test.compile" if test else "crate.compile." + crate_type, target or host_triple),
        presentation = _rust_action_metadata(ctx, target or host_triple, _rust_platform_usage(ctx, target, host_triple, crate_type), crate_type),
        source_files = _action_source_files(srcs),
        argv = argv,
        inputs = _unique(srcs + source_inputs + dep_inputs + build_inputs + dependency_build_outputs + dependency_build_inputs + linker_script_inputs + (_rust_native_dep_link_inputs(deps) if crate_type != "rlib" else []) + _rust_extra_inputs(ctx)),
        outputs = outputs + ([metadata] if metadata else []),
        ready_outputs = ready_outputs,
        input_discovery = _rust_input_discovery(output + ".d", output + ".struo-inputs", [] if materialized_sources else srcs + source_inputs + _rust_extra_inputs(ctx), environment_only = True),
        env = compile_env,
        cwd = compile_cwd,
        # Only consumed bytes matter, not which generator inputs produced them.
        depends_on_prior_actions = False,
        toolchain_identity = identity + linker_identity,
        identifier = _rust_action_identifier(ctx, "rustc"),
        local_state = local_state,
        local_args = _rust_local_state_args(local_state, output, metadata),
    )
    own_proc_macro_search = []
    own_proc_macro_extern = []
    if crate_type == "proc-macro" and host_os() == "windows":
        staged = _rust_stage_proc_macro_for_search(ctx, output)
        own_proc_macro_search = [staged]
        own_proc_macro_extern = [crate_name + "=" + staged]
    own_android_native_libraries = []
    android_abi = _rust_android_abi(ctx, target, crate_type)
    if android_abi and (crate_type == "cdylib" or crate_type == "dylib"):
        own_android_native_libraries.append({"abi": android_abi, "path": output})
    own_native_archives = [output] if crate_type == "staticlib" else []
    own_build_script_outputs = [build_stdout] if build_stdout else []
    own_build_script_inputs = [build_out_dir] if build_out_dir else []
    provider = {
        "label_id": ctx["label"]["id"],
        "target_kind": provider_kind,
        "crate_name": crate_name,
        "crate_type": crate_type,
        "cargo_profile_debug": _cargo_unit_debug_enabled(ctx),
        "target": target,
        "root": crate_root,
        "out_dir": build_out_dir,
        "links": _rust_manifest_links(ctx),
        "build_script_stdout": build_stdout,
        "rlib": output if crate_type == "rlib" else None,
        "rmeta": metadata,
        "transitive_metadata": _collect_transitive_set(_rust_metadata_deps(_rust_rlib_deps(deps)), "transitive_rlibs", [metadata or output] if crate_type == "rlib" else []),
        "binary": output if crate_type == "bin" else None,
        "binary_name": _rust_attr(ctx, "_binary_output_name", crate_name) if crate_type == "bin" else "",
        "staticlib": output if crate_type == "staticlib" else None,
        "dylib": output if crate_type == "cdylib" or crate_type == "dylib" else None,
        "proc_macro": output if crate_type == "proc-macro" else None,
        "transitive_rlibs": _collect_transitive_set(_rust_rlib_deps(deps), "transitive_rlibs", [output] if crate_type == "rlib" else []),
        "transitive_proc_macros": _collect_transitive(deps, "transitive_proc_macros", [output] if crate_type == "proc-macro" else []),
        "transitive_build_script_outputs": _collect_transitive(_rust_rlib_deps(deps), "transitive_build_script_outputs", own_build_script_outputs),
        "transitive_build_script_inputs": _collect_transitive(_rust_rlib_deps(deps), "transitive_build_script_inputs", own_build_script_inputs),
        "transitive_proc_macro_search": _collect_transitive(deps, "transitive_proc_macro_search", own_proc_macro_search),
        "transitive_proc_macro_externs": _collect_transitive(deps, "transitive_proc_macro_externs", own_proc_macro_extern),
        "transitive_sources": _collect_transitive_set(deps, "transitive_sources", srcs),
        "transitive_data": _collect_transitive(deps, "transitive_data", _rust_data_inputs(ctx)),
        "archive": output if crate_type == "staticlib" else "",
        "transitive_archives": _collect_transitive(deps, "transitive_archives", own_native_archives),
        "transitive_linkopts": _collect_transitive(deps, "transitive_linkopts", _rust_native_linkopts(ctx)),
        "transitive_native_link_inputs": _rust_native_dep_link_inputs(deps),
        "transitive_native_linkopts": _unique(_rust_native_linkopts(ctx) + _rust_native_dep_linkopts(deps)),
        "android_abi": android_abi,
        "android_native_libraries": own_android_native_libraries,
        "transitive_android_native_libraries": _rust_collect_android_native_libraries(deps, own_android_native_libraries),
    }
    # Dependents read what the build script wrote, which is final before this
    # crate's own compile starts.
    if build_out_dir and not compiled_build_script:
        provider["action_completion_outputs"] = [build_out_dir, build_stdout]
    if test:
        provider["test_binary"] = output
    if crate_type == "bin" and not test:
        provider.update(_struo_executable_fields(
            output,
            runtime_files = provider["transitive_data"],
            os = _rust_executable_os(target),
            architecture = _rust_executable_architecture(target),
        ))
    return provider

def _rust_library_llvm_ir_compile(ctx, llvm_ir_mode):
    target = _rust_effective_target(ctx, "lib")
    rustc, rust_identity, host_triple = _rustc_toolchain(target)
    crate_name = _rust_crate_name(ctx)
    edition = _rust_attr(ctx, "edition", "2021")
    crate_root = _rust_crate_root(ctx, "src/lib.rs")
    source_inputs = _rust_source_inputs(ctx, None)
    srcs = _rust_sources(ctx, crate_root, None)
    aliases = _rust_aliases(ctx)
    deps = _rust_resolved_deps(ctx, include_dev = False)
    dep_args = _rust_dep_args(deps, aliases)
    dep_search_args, dep_inputs = _rust_search_paths_and_inputs(deps, aliases)
    feature_flags = _rust_feature_flags(ctx)
    compile_env = _rust_compile_action_env(ctx, target, host_triple)
    _rust_add_rustc_runtime_env(compile_env, rustc, host_triple)

    opt_level = _rust_attr(ctx, "llvm_opt_level", "3")
    req_partitions = _rust_attr(ctx, "llvm_ir_partitions", 1)
    partitions = req_partitions if req_partitions > 0 else 1
    tc = _llvm_ir_toolchain(
        ctx,
        needs_cxx = False,
        needs_lld = False,
        needs_python = partitions > 1,
        needs_ar = True,
    )

    raw_bc = declare_output("llvm_ir/" + _llvm_ir_safe_name(crate_name) + ".raw.bc")
    rustc_args = [
        rustc,
        "--crate-name",
        crate_name,
        "--crate-type",
        "lib",
        "--edition",
        edition,
        "-C",
        "opt-level=" + opt_level,
        "-C",
        "no-prepopulate-passes",
        "-C",
        "codegen-units=1",
        "-C",
        "relocation-model=pic",
        "--emit=llvm-bc=" + raw_bc,
    ]
    if target:
        rustc_args.extend(["--target", target])
    rustc_args.extend(feature_flags)
    rustc_args.extend(dep_args)
    rustc_args.extend(dep_search_args)
    rustc_args.extend(_rust_attr(ctx, "rustc_flags", []))
    rustc_args.append(crate_root)

    all_inputs = _unique(srcs + source_inputs + dep_inputs)
    run_action(
        display_name = "Emit Rust raw LLVM bitcode · " + crate_name,
        resources = {"memory_bytes": 1024 * 1024 * 1024},
        presentation = _action_metadata(context = [_action_context("llvm.stage", "emit-ir")]),
        source_files = _action_source_files(srcs),
        argv = rustc_args,
        inputs = all_inputs,
        outputs = [raw_bc],
        depends_on_prior_actions = False,
        env = compile_env,
        toolchain_identity = rust_identity,
        identifier = ctx["label"]["id"] + ":rust-emit-raw-bc",
    )

    unit_prefix = _llvm_ir_safe_name(ctx["label"]["id"])
    shards = _llvm_ir_partition_module(ctx, raw_bc, True, partitions, unit_prefix, tc, compile_env, source_files = srcs)
    own_units, shard_objs = _llvm_ir_prelink_shards(
        ctx,
        shards,
        opt_level,
        llvm_ir_mode,
        tc,
        compile_env,
        gc_sections = True,
        source_files = srcs,
    )
    archive = declare_output("lib" + crate_name + ".a")
    run_action(
        display_name = "Archive Rust LLVM library · " + crate_name,
        resources = {"memory_bytes": 512 * 1024 * 1024},
        source_files = _action_source_files(shard_objs),
        argv = [tc["ar"], "crs", archive] + shard_objs,
        inputs = shard_objs,
        outputs = [archive],
        clean_paths = [archive],
        depends_on_prior_actions = False,
        env = compile_env,
        toolchain_identity = tc["identity"],
        identifier = ctx["label"]["id"] + ":rust-llvm-archive",
    )

    dep_units, dep_replaced_map = _llvm_ir_collect_deps(deps, own_units)
    replaced_archives = list(dep_replaced_map.keys())
    replaces_archive = archive if llvm_ir_mode == "thin_lto" else ""
    if replaces_archive and replaces_archive not in replaced_archives:
        replaced_archives.append(replaces_archive)

    return {
        "rust_crate": True,
        "c_provider": True,
        "llvm_ir_provider": len(dep_units) > 0,
        "llvm_ir_units": own_units,
        "transitive_llvm_ir_units": dep_units,
        "llvm_ir_replaces_archive": replaces_archive,
        "transitive_llvm_ir_replaced_archives": replaced_archives,
        "llvm_ir_uses_cxx": False,
        "label_id": ctx["label"]["id"],
        "target_kind": "rust_library",
        "crate_name": crate_name,
        "archive": archive,
        "static_library": archive,
        "static_libraries": [archive],
        "dynamic_libraries": [],
        "transitive_static_libraries": transitive_set(direct = [archive]),
        "transitive_dynamic_libraries": transitive_set(direct = []),
        "transitive_linkopts": [],
        "transitive_headers": transitive_set(direct = []),
        "transitive_include_dirs": transitive_set(direct = []),
        "transitive_quote_include_dirs": transitive_set(direct = []),
        "transitive_system_include_dirs": transitive_set(direct = []),
        "transitive_framework_include_dirs": transitive_set(direct = []),
        "transitive_defines": transitive_set(direct = []),
        "transitive_data": transitive_set(direct = []),
        "affected_inputs": all_inputs,
        "default_output": archive,
        "test_crate": _rust_test_crate_record(ctx),
    }

def _rust_library_impl(ctx):
    llvm_ir_mode = _rust_attr(ctx, "llvm_ir_mode", "")
    if llvm_ir_mode in ("thin_lto", "partitioned"):
        return _rust_library_llvm_ir_compile(ctx, llvm_ir_mode)
    crate_type = _rust_attr(ctx, "crate_type", "rlib")
    provider = _rust_compile(ctx, crate_type, "src/lib.rs", _rust_output_name(ctx, crate_type))
    provider["test_crate"] = _rust_test_crate_record(ctx)
    return provider

# Library attributes a `rust_test` naming the library in `crate` compiles
# with, resolved in the library's configuration.
_RUST_TEST_CRATE_ATTRS = ["edition", "features", "crate_features", "rustc_flags", "env", "rustc_env", "crate_aliases", "aliases", "named_deps", "cargo_package", "cap_lints", "cargo_config_env"]
_RUST_TEST_CRATE_LIST_ATTRS = ["features", "crate_features", "rustc_flags"]
_RUST_TEST_CRATE_MAP_ATTRS = ["env", "rustc_env", "crate_aliases", "aliases", "named_deps", "cargo_config_env"]

def _rust_test_crate_record(ctx):
    if _rust_attr(ctx, "_cargo_materialized_source_root", "") or _rust_source_dep_roots(ctx):
        return {"unsupported": "compiles materialized Cargo package sources"}
    attrs = {"crate_name": _rust_crate_name(ctx)}
    for key in _RUST_TEST_CRATE_ATTRS:
        value = _rust_attr(ctx, key, None)
        if value != None:
            attrs[key] = value
    for key in ["env", "rustc_env"]:
        manifest_dir = (attrs.get(key) or {}).get("CARGO_MANIFEST_DIR")
        if manifest_dir:
            env = dict(attrs[key])
            env["CARGO_MANIFEST_DIR"] = _rust_manifest_dir(ctx, manifest_dir)
            attrs[key] = env
    crate_root = _rust_crate_root(ctx, "src/lib.rs")
    staged = _rust_staged_sources(ctx)
    return {
        "attrs": attrs,
        "build_script": _package_relative(ctx, _rust_attr(ctx, "build_script", "")),
        "crate_root": crate_root,
        "staged": {"root": staged["root"], "tree": staged["tree"]} if staged else None,
        "sources": _rust_sources(ctx, crate_root),
        "source_inputs": _rust_source_inputs(ctx),
        "compile_data_inputs": _rust_compile_data_inputs(ctx),
        "env_file_inputs": _rust_env_file_inputs(ctx),
        "data_inputs": _rust_data_inputs(ctx),
    }

# A workspace path written so `_package_relative` in `ctx`'s package resolves
# it back to the same workspace path.
def _rust_path_from_package(ctx, path):
    package = ctx["label"]["package"]
    if not path or not package or _is_absolute_path(path):
        return path
    if path.startswith(package + "/"):
        return path[len(package) + 1:]
    return "../" * len(package.split("/")) + path

# The context a `rust_test` with `crate` compiles in: the library's sources,
# crate root, crate name, edition, flags and environment, plus the test's own
# `srcs` and settings, following Bazel's rules_rust. The `crate` role inherits
# the library's dependency edges at graph loading, so `deps` and the other
# roles already hold the library's dependencies.
def _rust_test_crate_ctx(ctx):
    crates = _rust_dependency_role(ctx, "crate")
    if not crates:
        return ctx
    label_id = ctx["label"]["id"]
    library = crates[0]
    library_id = library.get("label_id") or ""
    record = library.get("test_crate")
    if not record:
        _diagnostic_fail(
            "rust_test_crate_not_library",
            "crate",
            label_id + ": `crate` names `" + library_id + "`, which is not a `rust_library`, so its sources cannot be compiled as a test",
            "Set `crate` to a `rust_library` target, or remove `crate` and list the crate's sources in `srcs` and its dependencies in `deps`",
        )
    if record.get("unsupported"):
        _diagnostic_fail(
            "rust_test_crate_unsupported",
            "crate",
            label_id + ": `crate` names `" + library_id + "`, which " + record["unsupported"] + "; `rust_test` cannot compile such a crate as a test yet",
            "Remove `crate` and declare the crate's `srcs`, `crate_root`, `build_script` and `deps` on `" + label_id + "`",
        )
    own = ctx["attr"]
    if own.get("crate_root") != None:
        _diagnostic_fail(
            "rust_test_crate_root_conflict",
            "crate_root",
            label_id + ": `crate_root` cannot be set together with `crate`; the test compiles the crate root of `" + library_id + "`",
            "Remove `crate_root` from `" + label_id + "`. Declare extra test modules from the crate root of `" + library_id + "`, for example `#[cfg(test)] mod extra_tests;`, and list their files in `srcs`",
        )
    attrs = dict(own)
    for key, value in (record.get("attrs") or {}).items():
        if key in _RUST_TEST_CRATE_LIST_ATTRS:
            attrs[key] = value + _rust_attr(ctx, key, [])
        elif key in _RUST_TEST_CRATE_MAP_ATTRS:
            merged = dict(value)
            if key in ["env", "rustc_env"] and merged.get("CARGO_MANIFEST_DIR"):
                merged["CARGO_MANIFEST_DIR"] = _rust_path_from_package(ctx, merged["CARGO_MANIFEST_DIR"])
            merged.update(_rust_attr(ctx, key, {}))
            attrs[key] = merged
        elif own.get(key) == None:
            attrs[key] = value
    merged = dict(ctx)
    library_staged = record.get("staged")
    library_files = {path: True for path in (library_staged or {}).get("tree", {}).values()}
    own_tree = _rust_source_tree(ctx, skip = library_files)
    if library_staged or own_tree != None:
        # The library's crate root finds the test's own modules, and the test's
        # generated files, only in one staged tree.
        tree = dict(library_staged["tree"]) if library_staged else {path: path for path in record["source_inputs"]}
        tree.update(own_tree or {path: path for path in _rust_package_glob(ctx, ctx["srcs"]) if path not in library_files})
        root = _rust_stage(ctx, tree)
        crate_root = record["crate_root"]
        if library_staged:
            crate_root = crate_root[len(library_staged["root"]) + 1:]
        attrs["crate_root"] = root + "/" + crate_root
        attrs["_resolved_sources"] = _unique([root + "/" + path for path in tree if path.endswith(".rs")] + [attrs["crate_root"]])
        attrs["_resolved_source_inputs"] = [root + "/" + path for path in tree]
        merged["deps_by_role"] = {role: deps for role, deps in ctx["deps_by_role"].items() if role != "srcs"}
    else:
        attrs["crate_root"] = _rust_path_from_package(ctx, record["crate_root"])
        own_sources = _filter_by_extensions(_rust_package_glob(ctx, ctx["srcs"]), [".rs"])
        attrs["_resolved_sources"] = _unique(record["sources"] + own_sources)
        attrs["_resolved_source_inputs"] = _unique(record["source_inputs"] + _rust_source_inputs(ctx))
    attrs["_resolved_compile_data_inputs"] = _unique(record["compile_data_inputs"] + _rust_compile_data_inputs(ctx))
    attrs["_resolved_env_file_inputs"] = _unique(record["env_file_inputs"] + _rust_env_file_inputs(ctx))
    attrs["_resolved_data_inputs"] = _unique(record["data_inputs"] + _rust_data_inputs(ctx))
    if record.get("build_script"):
        # As in Cargo, the test compiles with the output directory and
        # directives of the library's build script run instead of running it
        # again.
        attrs["build_script"] = _rust_path_from_package(ctx, record["build_script"])
        run = {"label_id": library_id, "out_dir": library["out_dir"], "build_script_stdout": library["build_script_stdout"], "materialized_sources": []}
        merged["deps_by_role"] = dict(merged["deps_by_role"], build_script_deps = [run])
    merged["attr"] = attrs
    return merged

def _rust_mobile_output_prefix(provider, variant):
    return "rust-mobile/" + (provider.get("label_id") or "dependency") + "/" + variant + "/"

def _rust_mobile_variant_ctx(ctx, provider, target_attr, variant, materialized = None):
    target = provider.get(target_attr) or ""
    if not target:
        fail((provider.get("label_id") or "rust_mobile_library") + ": `" + target_attr + "` is required")
    if materialized == None:
        materialized = {}
    deps = []
    for dep in provider.get("mobile_deps") or []:
        deps.append(_rust_mobile_rlib_provider(ctx, dep, target_attr, variant, materialized))
    attrs = {}
    for key, value in (provider.get("attrs") or {}).items():
        attrs[key] = value
    attrs["target"] = target
    attrs["_output_prefix"] = _rust_mobile_output_prefix(provider, variant)
    attrs["_resolved_sources"] = provider.get("resolved_sources") or []
    attrs["_resolved_source_inputs"] = provider.get("source_inputs") or []
    attrs["_resolved_build_script_inputs"] = provider.get("build_script_inputs") or []
    attrs["_resolved_data_inputs"] = provider.get("data_inputs") or []
    attrs["_resolved_compile_data_inputs"] = provider.get("compile_data_inputs") or []
    attrs["_resolved_env_file_inputs"] = provider.get("env_file_inputs") or []
    variant_ctx = {
        "label": provider["label"],
        "attr": attrs,
        "srcs": provider.get("srcs") or [],
        "deps": deps,
        "build_dir": ctx.get("build_dir") or _rust_build_dir(ctx),
        "scratch_dir": ctx.get("scratch_dir") or _rust_scratch_dir(ctx),
        "_action_suffix": variant,
        "_history_consumer": (ctx.get("label") or {}).get("id") or "",
    }
    for key in ["build_deps", "verb", "run"]:
        value = ctx.get(key)
        if value != None:
            variant_ctx[key] = value
    return variant_ctx

def _rust_mobile_rlib_provider(ctx, provider, target_attr, variant, materialized):
    cache_key = variant + "\x00rlib\x00" + (provider.get("label_id") or "")
    cached = materialized.get(cache_key)
    if cached != None:
        return cached
    variant_ctx = _rust_mobile_variant_ctx(ctx, provider, target_attr, variant, materialized)
    result = _rust_compile(variant_ctx, "rlib", "src/lib.rs", _rust_output_name(variant_ctx, "rlib"))
    materialized[cache_key] = result
    return result

def _rust_mobile_library_impl(ctx):
    crate_root = _rust_crate_root(ctx, "src/lib.rs")
    resolved_sources = _rust_sources(ctx, crate_root)
    return {
        "label": ctx["label"],
        "label_id": ctx["label"]["id"],
        "target_kind": "rust_mobile_library",
        "attrs": ctx["attr"],
        "srcs": ctx["srcs"],
        "crate_name": _rust_crate_name(ctx),
        "root": crate_root,
        "apple_target": _rust_attr(ctx, "apple_target", ""),
        "android_target": _rust_attr(ctx, "android_target", ""),
        "mobile_deps": ctx["deps"],
        "resolved_sources": resolved_sources,
        "source_inputs": _rust_source_inputs(ctx),
        "build_script_inputs": _rust_build_script_inputs(ctx),
        "data_inputs": _rust_data_inputs(ctx),
        "compile_data_inputs": _rust_compile_data_inputs(ctx),
        "env_file_inputs": _rust_env_file_inputs(ctx),
        "transitive_sources": _collect_transitive(ctx["deps"], "transitive_sources", resolved_sources),
        "transitive_data": _collect_transitive(ctx["deps"], "transitive_data", _rust_data_inputs(ctx)),
    }

def _rust_mobile_apple_provider(ctx, provider, materialized = None):
    if provider.get("target_kind") != "rust_mobile_library":
        return provider
    if materialized == None:
        materialized = {}
    cache_key = "apple\x00" + (provider.get("label_id") or "")
    cached = materialized.get(cache_key)
    if cached != None:
        return cached
    apple_ctx = _rust_mobile_variant_ctx(ctx, provider, "apple_target", "apple", materialized)
    apple = _rust_compile(apple_ctx, "staticlib", "src/lib.rs", _rust_output_name(apple_ctx, "staticlib"))
    result = {
        "label_id": provider.get("label_id") or "",
        "target_kind": "rust_mobile_library",
        "crate_name": provider.get("crate_name") or "",
        "root": provider.get("root") or "",
        "apple_target": provider.get("apple_target") or "",
        "archive": apple.get("archive") or "",
        "staticlib": apple.get("staticlib"),
        "transitive_archives": apple.get("transitive_archives") or [],
        "transitive_linkopts": apple.get("transitive_linkopts") or [],
        "transitive_sources": apple.get("transitive_sources") or [],
        "transitive_data": apple.get("transitive_data") or [],
    }
    materialized[cache_key] = result
    return result

def _rust_mobile_android_provider(ctx, provider, materialized = None):
    if provider.get("target_kind") != "rust_mobile_library":
        return provider
    if materialized == None:
        materialized = {}
    cache_key = "android\x00" + (provider.get("label_id") or "")
    cached = materialized.get(cache_key)
    if cached != None:
        return cached
    android_ctx = _rust_mobile_variant_ctx(ctx, provider, "android_target", "android", materialized)
    android = _rust_compile(android_ctx, "cdylib", "src/lib.rs", _rust_output_name(android_ctx, "cdylib"))
    result = {
        "label_id": provider.get("label_id") or "",
        "target_kind": "rust_mobile_library",
        "crate_name": provider.get("crate_name") or "",
        "root": provider.get("root") or "",
        "android_target": provider.get("android_target") or "",
        "android_abi": android.get("android_abi") or "",
        "dylib": android.get("dylib"),
        "android_native_libraries": android.get("android_native_libraries") or [],
        "transitive_android_native_libraries": android.get("transitive_android_native_libraries") or [],
        "transitive_sources": android.get("transitive_sources") or [],
        "transitive_data": android.get("transitive_data") or [],
    }
    materialized[cache_key] = result
    return result

def _apple_materialize_native_dep(ctx, dep, state = None):
    return _rust_mobile_apple_provider(ctx, dep, state)

def _android_materialize_native_dep(ctx, dep, state = None):
    return _rust_mobile_android_provider(ctx, dep, state)

def _rust_runtime_data(ctx):
    return _collect_transitive(_rust_resolved_deps(ctx), "transitive_data", _rust_data_inputs(ctx))

def _rust_run_args(ctx):
    return (ctx.get("run") or {}).get("args") or []

def _rust_binary_run_env(ctx, run_dir):
    env = {"HOME": execution_path(run_dir + "/home")}
    for key, value in _rust_process_env().items():
        env[key] = value
    _rust_merge_env_lower_precedence(env, _rust_cargo_config_env(ctx))
    for key, value in _rust_host_env(_rust_attr(ctx, "env_inherit", [])).items():
        env[key] = value
    for key, value in _rust_attr(ctx, "run_env", {}).items():
        env[key] = value
    return env

def _rust_binary_impl(ctx):
    if ctx["verb"] == "run":
        binary = ctx["build_dir"] + "/" + _rust_output_name(ctx, "bin")
        runtime_data = _rust_runtime_data(ctx)
        run_dir = ctx["build_dir"] + "/run"
        marker = run_dir + "/run.json"
        log = run_dir + "/stdout.log"
        prepare_path(run_dir, kind = "directory", identifier = _rust_action_identifier(ctx, "run-prepare"))
        run_action(
            display_name = "Run Rust executable · " + ctx["label"]["name"],
            source_files = _action_source_files(_unique([binary] + runtime_data)),
            argv = [binary] + _rust_attr(ctx, "args", []) + _rust_run_args(ctx),
            inputs = _unique([binary] + runtime_data),
            outputs = [run_dir, log],
            stdout = log,
            stderr = log,
            env = _rust_binary_run_env(ctx, run_dir),
            cacheable = False,
            toolchain_identity = "struo.rust.run.v1\x00" + binary,
            identifier = _rust_action_identifier(ctx, "run"),
        )
        write_path(marker, _run_result_json(ctx["label"]["id"]))
        return {
            "label_id": ctx["label"]["id"],
            "target_kind": "rust_binary",
            "binary": binary,
            "transitive_data": runtime_data,
        }
    return _rust_compile(ctx, "bin", "src/main.rs", _rust_output_name(ctx, "bin"))

# Cargo runs a test binary from its package root and hands it the same
# `CARGO_*` description of the package that the compiler saw, so a test can
# locate fixtures with a package-relative path or read its own version.
def _rust_test_cwd(ctx):
    directory = _rust_attr(ctx, "test_cwd", "")
    if not directory:
        return None
    resolved = _rust_manifest_dir(ctx, directory)
    return resolved if resolved and resolved != "." else None

# A test that runs from its package root reaches for fixtures with
# package-relative paths, and Cargo has no way to tell which files those are.
# Declaring the package's own sources as run inputs is the honest
# over-approximation: it is the same set the test binary compiled from, so it
# adds nothing to the cache key that was not already there, and it is what a
# sandboxed or remote run needs staged beside the binary.
def _rust_test_package_inputs(ctx):
    if not _rust_test_cwd(ctx):
        return []
    return _rust_source_inputs(ctx)

def _rust_cargo_runtime_env(ctx):
    return {
        key: value
        for key, value in _rust_compile_env(ctx).items()
        if key.startswith("CARGO_")
    }

def _rust_test_env(ctx, test_dir):
    env = {"HOME": execution_path(_rust_scratch_dir(ctx) + "/test-home")}
    for key, value in _rust_process_env().items():
        env[key] = value
    for key, value in _rust_cargo_runtime_env(ctx).items():
        env[key] = value
    for key, value in _rust_bin_exe_env(ctx).items():
        env[key] = value
    _rust_merge_env_lower_precedence(env, _rust_cargo_config_env(ctx))
    for key, value in _rust_host_env(_rust_attr(ctx, "env_inherit", [])).items():
        env[key] = value
    for key, value in _rust_attr(ctx, "test_env", {}).items():
        env[key] = value
    return env

def _rust_test_info(ctx, test_binary, results, log, native_results, test_dir):
    args = _rust_attr(ctx, "args", []) + _rust_test_filter_args(ctx)
    labels = _rust_attr(ctx, "labels", [])
    timeout_ms = _rust_attr(ctx, "timeout_ms", None)
    return {
        "schema": "struo.test_info.v1",
        "target": ctx["label"]["id"],
        "runner": {
            "type": "rust_libtest",
            "display_name": "Rust libtest",
            "metadata": {},
        },
        "command": {
            "argv": [test_binary] + args,
            "env": _rust_test_env(ctx, test_dir),
            "cwd": _rust_test_cwd(ctx) or ".",
        },
        "outputs": {
            "results": results,
            "logs": [log],
            "native_results": [native_results],
            "coverage": [],
        },
        "listing": {
            "supported": True,
            "strategy": "libtest_list",
        },
        "filtering": {
            "case_filtering": "runner_args",
        },
        "sharding": {
            "supported": False,
        },
        "retries": {
            "supported": False,
            "default_attempts": 1,
        },
        "execution": {
            "cacheable": not _rust_coverage_per_test(ctx) and _rust_attr(ctx, "cacheable", True),
            "timeout_ms": timeout_ms,
            "run_from_workspace_root": True,
        },
        "labels": labels,
        "metadata": {},
    }

def _rust_test_filter_args(ctx):
    filters = (ctx.get("test") or {}).get("filters") or []
    if len(filters) > 1:
        fail(ctx["label"]["id"] + ": Rust libtest execution currently accepts one explicit test unit")
    if not filters:
        return []
    return [_test_unit_suffix(ctx, filters[0]), "--exact"]

def _rust_test_runner_source():
    return """use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::Path;
use std::process::{self, Command, Output};

// libtest only measures per-test time behind `-Z unstable-options --report-time`,
// which a stable test binary accepts when RUSTC_BOOTSTRAP is set in its
// environment. The runner probes the flags with `--list` and keeps the plain
// invocation whenever the binary rejects them or lists different cases.
const REPORT_TIME_ARGS: [&str; 3] = ["-Z", "unstable-options", "--report-time"];
const FAILURE_MESSAGE_LIMIT: usize = 4000;
const TEST_MODES: [&str; 3] = [" - should panic", " - compile fail", " - compile"];

#[derive(Debug, Clone, PartialEq)]
struct CaseOutcome {
    status: String,
    duration_ms: Option<u64>,
    failure: Option<String>,
}

fn main() {
    let args = env::args().collect::<Vec<_>>();
    if args.len() < 8 {
        eprintln!("usage: struo-rust-test-runner <binary> <results> <log> <native-results> <target> <cwd> <report-time|no-report-time> [args...]");
        process::exit(2);
    }
    let binary = &args[1];
    let results = &args[2];
    let log = &args[3];
    let native_results = &args[4];
    let target = &args[5];
    let cwd = &args[6];
    let report_time_requested = args[7] == "report-time";
    let runner_args = &args[8..];

    create_parent(results);
    create_parent(log);
    create_parent(native_results);

    let list_output = test_command(binary, cwd, false, &["--list"], runner_args).output();
    let (list_text, list_succeeded) = match &list_output {
        Ok(output) => (output_text(output), output.status.success()),
        Err(error) => (format!("failed to list tests: {error}\\n"), false),
    };
    let cases = parse_list(&list_text);
    if let Some(inventory) = env::var_os("STRUO_TEST_INVENTORY") {
        let _ = fs::remove_file(&inventory);
        if !list_succeeded { process::exit(2); }
        let units = cases.iter().map(|case| json_string(&format!("{target}::{case}"))).collect::<Vec<_>>();
        fs::write(inventory, format!("{{\\"schema\\":\\"struo.test_inventory.v1\\",\\"target\\":{},\\"units\\":[{}]}}", json_string(target), units.join(","))).expect("write inventory");
        process::exit(0);
    }
    let report_time = report_time_requested
        && list_succeeded
        && report_time_supported(binary, cwd, runner_args, &cases);

    let run_output = test_command(binary, cwd, report_time, &[], runner_args).output();
    let (run_text, exit_code, passed) = match run_output {
        Ok(output) => {
            let code = output.status.code().unwrap_or(1);
            (output_text(&output), code, output.status.success())
        }
        Err(error) => (format!("failed to run tests: {error}\\n"), 1, false),
    };

    let outcomes = parse_outcomes(&run_text, &cases, passed);
    let report = report_json(target, &cases, &outcomes, passed, log, native_results);
    let run_flags = if report_time {
        format!(" {}", REPORT_TIME_ARGS.join(" "))
    } else {
        String::new()
    };
    fs::write(log, &run_text).expect("write log");
    fs::write(native_results, format!("$ {binary} --list\\n{list_text}\\n$ {binary}{run_flags}\\n{run_text}")).expect("write native results");
    fs::write(results, report).expect("write results");
    if !passed {
        eprint!("{run_text}");
    }
    process::exit(exit_code);
}

fn test_command(binary: &str, cwd: &str, report_time: bool, leading_args: &[&str], runner_args: &[String]) -> Command {
    let mut command = if let (Some(trace), Some(output)) = (env::var_os("STRUO_PROCESS_TRACE"), env::var_os("STRUO_PROCESS_TRACE_OUTPUT")) {
        let mut command = Command::new(trace);
        command.args(["-f", "-e", "trace=process", "-e", "raw=execve,execveat", "-o"]).arg(output).arg(binary);
        if !leading_args.is_empty() { command.env("LLVM_PROFILE_FILE", "/dev/null"); }
        command
    } else { Command::new(binary) };
    // On macOS the coverage process hook stands in for strace: only the
    // measured run loads it, so listing leaves no process or profile behind.
    if let Some(hook) = env::var_os("STRUO_PROCESS_HOOK") {
        if leading_args.is_empty() {
            let mut inserted = env::var_os("DYLD_INSERT_LIBRARIES").filter(|value| !value.is_empty()).map(|mut value| { value.push(":"); value }).unwrap_or_default();
            inserted.push(hook);
            command.env("DYLD_INSERT_LIBRARIES", inserted);
        } else {
            command.env("LLVM_PROFILE_FILE", "/dev/null");
        }
    }
    // rustdoc runs doctests itself and hands libtest only the arguments
    // that follow `--test-args`.
    let rustdoc = env::var_os("STRUO_RUSTDOC_ARGFILE");
    if let Some(argfile) = &rustdoc {
        let mut arg = std::ffi::OsString::from("@");
        arg.push(argfile);
        command.arg(arg);
        command.env_remove("STRUO_RUSTDOC_ARGFILE");
        add_build_script_directives(&mut command);
    }
    if report_time && env::var_os("RUSTC_BOOTSTRAP").is_none() {
        command.env("RUSTC_BOOTSTRAP", "1");
    }
    let report_args: &[&str] = if report_time { &REPORT_TIME_ARGS } else { &[] };
    let libtest_args = report_args.iter().copied().chain(leading_args.iter().copied()).chain(runner_args.iter().map(String::as_str));
    for arg in libtest_args {
        if rustdoc.is_some() { command.arg("--test-args"); }
        command.arg(arg);
    }
    command.current_dir(cwd);
    command
}

// As Cargo does for doctests, rustdoc gets the cfgs, environment, link
// arguments, and native search paths the library's build script printed, and
// the native search paths its dependencies' build scripts printed.
fn add_build_script_directives(command: &mut Command) {
    let root = env::var("STRUO_RUSTDOC_EXECUTION_ROOT").unwrap_or_default();
    let out_root = env::var("STRUO_RUSTDOC_OUT_ROOT").unwrap_or_default();
    let directives = |path: &str| -> Vec<(String, String)> {
        fs::read_to_string(path).expect("read build script output").lines()
            .map(|line| line.replace("STRUO_BUILD_SCRIPT_ROOT_MARKER", &root))
            .filter_map(|line| {
                let rest = line.strip_prefix("cargo::").or_else(|| line.strip_prefix("cargo:"))?;
                let (key, value) = rest.split_once('=')?;
                Some((key.to_owned(), value.to_owned()))
            })
            .collect()
    };
    let search_path = |value: &str| {
        let (kind, path) = match value.split_once('=') {
            Some((kind, path)) if !kind.contains('/') => (&value[..kind.len() + 1], path),
            _ => ("", value),
        };
        match path.find("/.struo/out/") {
            Some(index) => format!("{kind}{out_root}/{}", &path[index + "/.struo/out/".len()..]),
            None => value.to_owned(),
        }
    };
    if let Ok(own) = env::var("STRUO_RUSTDOC_BUILD_SCRIPT_OUTPUT") {
        for (key, value) in directives(&own) {
            match key.as_str() {
                "rustc-cfg" => { command.arg("--cfg").arg(value); }
                "rustc-check-cfg" => { command.arg("--check-cfg").arg(value); }
                "rustc-link-arg" => { command.arg("-C").arg(format!("link-arg={value}")); }
                "rustc-link-search" => { command.arg("-L").arg(search_path(&value)); }
                "rustc-env" => if let Some((name, value)) = value.split_once('=') { command.env(name, value); },
                _ => {}
            }
        }
    }
    for path in env::var("STRUO_RUSTDOC_DEPENDENCY_BUILD_SCRIPT_OUTPUTS").unwrap_or_default().lines() {
        for (key, value) in directives(path) {
            if key == "rustc-link-search" { command.arg("-L").arg(search_path(&value)); }
        }
    }
    for name in ["STRUO_RUSTDOC_EXECUTION_ROOT", "STRUO_RUSTDOC_OUT_ROOT", "STRUO_RUSTDOC_BUILD_SCRIPT_OUTPUT", "STRUO_RUSTDOC_DEPENDENCY_BUILD_SCRIPT_OUTPUTS"] {
        command.env_remove(name);
    }
}

fn report_time_supported(binary: &str, cwd: &str, runner_args: &[String], cases: &[String]) -> bool {
    match test_command(binary, cwd, true, &["--list"], runner_args).output() {
        Ok(output) => output.status.success() && parse_list(&output_text(&output)) == cases,
        Err(_) => false,
    }
}

fn create_parent(path: &str) {
    if let Some(parent) = Path::new(path).parent() {
        fs::create_dir_all(parent).expect("create output directory");
    }
}

fn output_text(output: &Output) -> String {
    let mut text = String::new();
    text.push_str(&String::from_utf8_lossy(&output.stdout));
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    text
}

fn parse_list(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines() {
        if let Some(name) = line.strip_suffix(": test") {
            out.push(name.to_string());
        }
    }
    out.sort();
    out.dedup();
    out
}

fn parse_outcomes(text: &str, cases: &[String], passed_run: bool) -> BTreeMap<String, CaseOutcome> {
    let known = cases.iter().map(String::as_str).collect::<BTreeSet<_>>();
    let lines = text.lines().collect::<Vec<_>>();
    let mut out = BTreeMap::new();
    let mut failure_order = Vec::new();
    // libtest prints captured output only in the `successes:` and `failures:`
    // sections after every result line, so result lines are read only before
    // the first section header that follows each case's first result line. A
    // test that prints a result-shaped line or a bare header under
    // `--nocapture` cannot change another case's verdict.
    let parsed = lines
        .iter()
        .map(|line| parse_result_line(line, &known))
        .collect::<Vec<_>>();
    let mut first_results = BTreeMap::new();
    for (index, result) in parsed.iter().enumerate() {
        if let Some((name, _)) = result {
            if known.is_empty() || known.contains(name.as_str()) {
                first_results.entry(name.clone()).or_insert(index);
            }
        }
    }
    let last_first_result = first_results.values().max().copied();
    let sections = lines
        .iter()
        .enumerate()
        .position(|(index, line)| {
            (*line == "failures:" || *line == "successes:")
                && (index == 0 || lines[index - 1].is_empty())
                && last_first_result.map_or(true, |last| index > last)
        })
        .unwrap_or(lines.len());
    for (name, outcome) in parsed.into_iter().take(sections).flatten() {
        // libtest exits successfully only when no test failed, so a failed
        // verdict in a passing run was printed by a test under `--nocapture`.
        if passed_run && outcome.status == "failed" {
            continue;
        }
        if outcome.status == "failed" && !failure_order.contains(&name) {
            failure_order.push(name.clone());
        }
        out.insert(name, outcome);
    }
    for (name, message) in parse_failure_messages(&lines[sections..], &failure_order) {
        if let Some(outcome) = out.get_mut(&name) {
            if outcome.status == "failed" {
                outcome.failure = Some(message);
            }
        }
    }
    out
}

fn parse_result_line(line: &str, known: &BTreeSet<&str>) -> Option<(String, CaseOutcome)> {
    let rest = line.strip_prefix("test ")?;
    let mut fallback = None;
    for (index, _) in rest.match_indices(" ... ") {
        let Some(outcome) = parse_outcome(&rest[index + 5..]) else {
            continue;
        };
        let name = case_name(rest[..index].trim_end(), known);
        if known.contains(name) {
            return Some((name.to_string(), outcome));
        }
        if fallback.is_none() {
            fallback = Some((name.to_string(), outcome));
        }
    }
    fallback
}

fn case_name<'a>(name: &'a str, known: &BTreeSet<&str>) -> &'a str {
    if known.contains(name) {
        return name;
    }
    for mode in TEST_MODES {
        if let Some(stripped) = name.strip_suffix(mode) {
            return stripped;
        }
    }
    name
}

fn parse_outcome(result: &str) -> Option<CaseOutcome> {
    let (verdict, duration_ms) = split_report_time(result);
    let status = if verdict == "ok" {
        "passed"
    } else if verdict == "FAILED" || verdict.starts_with("FAILED (") {
        "failed"
    } else if result == "ignored" || result.starts_with("ignored, ") {
        return Some(CaseOutcome { status: "skipped".to_string(), duration_ms: None, failure: None });
    } else {
        return None;
    };
    Some(CaseOutcome { status: status.to_string(), duration_ms, failure: None })
}

fn split_report_time(result: &str) -> (&str, Option<u64>) {
    let Some(start) = result.rfind(" <") else {
        return (result, None);
    };
    let Some(seconds) = result[start + 2..].strip_suffix("s>") else {
        return (result, None);
    };
    if seconds.is_empty() || !seconds.chars().all(|ch| ch.is_ascii_digit() || ch == '.') {
        return (result, None);
    }
    match seconds.parse::<f64>() {
        Ok(value) if value.is_finite() && value >= 0.0 => (&result[..start], Some((value * 1000.0).round() as u64)),
        _ => (result, None),
    }
}

fn failure_header(line: &str) -> Option<&str> {
    line.strip_prefix("---- ")?.strip_suffix(" stdout ----")
}

fn parse_failure_messages(lines: &[&str], failure_order: &[String]) -> BTreeMap<String, String> {
    let end = failure_list_start(lines).unwrap_or(lines.len());
    let mut out = BTreeMap::new();
    // A test can print another failed test's header. Every failed test has a
    // captured block, so a repeated header means the split is ambiguous; the
    // output then stays in the log rather than being attributed to a case.
    let mut header_counts = BTreeMap::new();
    for name in lines[..end].iter().filter_map(|line| failure_header(line)) {
        if failure_order.iter().any(|failed| failed == name) {
            *header_counts.entry(name).or_insert(0usize) += 1;
        }
    }
    if header_counts.values().any(|count| *count > 1) {
        return out;
    }
    let mut current: Option<(usize, Vec<&str>)> = None;
    for line in &lines[..end] {
        let header = failure_header(line)
            .and_then(|name| failure_order.iter().position(|failed| failed == name))
            .filter(|position| current.as_ref().map_or(true, |(index, _)| position > index));
        if let Some(position) = header {
            if let Some((index, body)) = current.take() {
                insert_failure_message(&mut out, &failure_order[index], &body);
            }
            current = Some((position, Vec::new()));
        } else if let Some((_, body)) = current.as_mut() {
            body.push(line);
        }
    }
    if let Some((index, body)) = current {
        insert_failure_message(&mut out, &failure_order[index], &body);
    }
    out
}

fn failure_list_start(lines: &[&str]) -> Option<usize> {
    let mut index = lines.iter().rposition(|line| line.starts_with("test result: "))?;
    while index > 0 && lines[index - 1].trim().is_empty() {
        index -= 1;
    }
    while index > 0 && lines[index - 1].starts_with("    ") {
        index -= 1;
    }
    if index > 0 && lines[index - 1] == "failures:" {
        Some(index - 1)
    } else {
        None
    }
}

fn insert_failure_message(out: &mut BTreeMap<String, String>, name: &str, body: &[&str]) {
    let message = body.join("\\n");
    let message = message.trim_end().trim_start_matches(|ch| ch == '\\n' || ch == '\\r');
    if message.is_empty() {
        return;
    }
    out.insert(name.to_string(), truncate_chars(message, FAILURE_MESSAGE_LIMIT));
}

fn truncate_chars(value: &str, limit: usize) -> String {
    match value.char_indices().nth(limit) {
        Some((index, _)) => value[..index].to_string(),
        None => value.to_string(),
    }
}

fn json_string(value: &str) -> String {
    let mut out = String::from("\\"");
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\\\\""),
            '\\\\' => out.push_str("\\\\\\\\"),
            '\\n' => out.push_str("\\\\n"),
            '\\r' => out.push_str("\\\\r"),
            '\\t' => out.push_str("\\\\t"),
            c if c < ' ' => out.push_str(&format!("\\\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn attempt_json(outcome: &CaseOutcome) -> String {
    let mut attempt = format!("{{\\"status\\":{}", json_string(&outcome.status));
    if let Some(duration_ms) = outcome.duration_ms.filter(|_| outcome.status != "skipped") {
        attempt.push_str(&format!(",\\"duration_ms\\":{duration_ms}"));
    }
    if let Some(message) = outcome.failure.as_deref().filter(|_| outcome.status == "failed") {
        attempt.push_str(&format!(",\\"failure\\":{{\\"message\\":{}}}", json_string(message)));
    }
    attempt.push('}');
    attempt
}

fn report_json(
    target: &str,
    cases: &[String],
    outcomes: &BTreeMap<String, CaseOutcome>,
    passed_run: bool,
    log: &str,
    native_results: &str,
) -> String {
    let mut case_records = Vec::new();
    let mut passed = 0usize;
    let mut failed = 0usize;
    let mut skipped = 0usize;
    for case in cases {
        let outcome = outcomes.get(case).cloned().unwrap_or_else(|| CaseOutcome {
            status: if passed_run { "passed" } else { "unknown" }.to_string(),
            duration_ms: None,
            failure: None,
        });
        match outcome.status.as_str() {
            "passed" => passed += 1,
            "failed" => failed += 1,
            "skipped" => skipped += 1,
            _ => {}
        }
        case_records.push(format!(
            "{{\\"id\\":{},\\"name\\":{},\\"suite\\":{},\\"status\\":{},\\"attempts\\":[{}],\\"runner_metadata\\":{{}}}}",
            json_string(&format!("{target}::{case}")),
            json_string(case),
            json_string(target),
            json_string(&outcome.status),
            attempt_json(&outcome),
        ));
    }
    let mut total = cases.len();
    if !passed_run && total == 0 {
        total = 1;
        failed = 1;
    }
    let run_status = if passed_run { "passed" } else { "failed" };
    // Doctest names hold source paths, so doctests keep their whole name.
    let metadata = if env::var_os("STRUO_RUSTDOC_ARGFILE").is_some() { "{}" } else { "{\\"suite_separator\\":\\"::\\"}" };
    format!(
        "{{\\"schema\\":\\"struo.test_results.v1\\",\\"target\\":{},\\"runner\\":{{\\"type\\":\\"rust_libtest\\",\\"metadata\\":{}}},\\"status\\":{},\\"summary\\":{{\\"total\\":{},\\"passed\\":{},\\"failed\\":{},\\"skipped\\":{},\\"flaky\\":0}},\\"cases\\":[{}],\\"artifacts\\":{{\\"logs\\":[{}],\\"native_results\\":[{}]}}}}\\n",
        json_string(target),
        metadata,
        json_string(run_status),
        total,
        passed,
        failed,
        skipped,
        case_records.join(","),
        json_string(log),
        json_string(native_results),
    )
}
""".replace("STRUO_BUILD_SCRIPT_ROOT_MARKER", _RUST_BUILD_SCRIPT_ROOT)

# rustdoc compiles a library's documentation examples and runs them in one
# step, so a doctest target builds nothing ahead of its run. The examples link
# against the library's rlib and the dependencies its tests see, as with
# `cargo test --doc`.
def _rust_doctest_impl(ctx):
    _rust_reject_unsupported_attrs(ctx, ["crate"])
    if _rust_attr(ctx, "coverage_per_test", False):
        fail(ctx["label"]["id"] + ": coverage_per_test does not support doctests; remove it from this rust_test")
    rustc, identity, host_triple = _rustc_toolchain("")
    target = _rust_target(ctx)
    if target and target != host_triple:
        fail(ctx["label"]["id"] + ": doctests run on the host target only; remove `target`")
    crate_name = _rust_crate_name(ctx)
    aliases = _rust_aliases(ctx)
    deps = _rust_resolved_deps(ctx, include_dev = True)
    search_args, search_inputs = _rust_search_paths_and_inputs(deps, aliases)
    linker_args, linker_identity = _rust_linker(ctx, "bin", "", host_triple)
    cwd = _rust_test_cwd(ctx)
    library = [dep for dep in deps if (dep.get("rlib") or dep.get("proc_macro")) and _rust_dep_crate_name(dep, aliases) == crate_name]
    # The metadata verb analyzes the target without its dependencies'
    # providers, so only building and running need the library.
    if not library and ctx["verb"] != "metadata":
        fail(ctx["label"]["id"] + ": doctests link against the library they document; add the rust_library or rust_proc_macro named `" + crate_name + "` to `deps`")
    library = library[0] if library else {}
    crate_type = "proc-macro" if library.get("proc_macro") else "lib"
    args = [
        "--test",
        _rust_crate_root(ctx, "src/lib.rs"),
        "--crate-name", crate_name,
        "--crate-type", crate_type,
        "--edition", _rust_attr(ctx, "edition", "2021"),
    ] + (["--test-run-directory", cwd] if cwd else []) + _rust_feature_flags(ctx) + _rust_builtin_extern_args(crate_type) + _rust_dep_args(deps, aliases) + _rust_inline_proc_macro_extern_args(deps, aliases) + search_args + linker_args + _rust_native_dep_link_args(deps)
    test_dir = _test_output_dir(ctx)
    argfile = declare_output("test/rustdoc.args")
    write_path(argfile, "\n".join(args) + "\n")
    rustdoc = _rust_execution_tool(rustc, "rustdoc")
    results = test_dir + "/test_results.json"
    log = test_dir + "/rust-libtest.log"
    native_results = test_dir + "/native_results.txt"
    env = _rust_compile_action_env(ctx, host_triple, host_triple)
    _rust_add_rustc_runtime_env(env, rustc, host_triple)
    _rust_add_windows_proc_macro_path(env, deps)
    env.update(_rust_test_env(ctx, test_dir))
    out_dir = library.get("out_dir")
    if out_dir:
        env["OUT_DIR"] = execution_path(out_dir)
    info = _rust_test_info(ctx, rustdoc, results, log, native_results, test_dir)
    info["command"]["argv"] = [rustdoc, "@" + argfile] + [value for arg in info["command"]["argv"][1:] for value in ["--test-args", arg]]
    info["command"]["env"] = dict(env)
    info["command"]["cwd"] = "."
    info["filtering"] = {"case_filtering": "unsupported"}
    provider = {
        "label_id": ctx["label"]["id"],
        "target_kind": "rust_test",
        "crate_name": crate_name,
        "test_info": info,
        "test_inventory": test_dir + "/inventory.json",
    }
    discovery = ctx["verb"] == "test-discovery"
    if ctx["verb"] != "test" and not discovery:
        return provider
    if (ctx.get("test") or {}).get("filters"):
        fail(ctx["label"]["id"] + ": doctests run as one unit and cannot select individual examples")

    runner_source = declare_output("test/StruoRustTestRunner.rs")
    runner = declare_output("test/struo-rust-test-runner" + _rust_output_extension("bin", ""))
    runner_rustc, runner_identity, runner_host_triple = _rustc_toolchain("")
    write_path(runner_source, _rust_test_runner_source())
    runner_env = _rust_compile_action_env(ctx, runner_host_triple, runner_host_triple)
    _rust_add_rustc_runtime_env(runner_env, runner_rustc, runner_host_triple)
    run_action(
        display_name = "Compile Rust test runner · " + ctx["label"]["name"],
        resources = _rust_action_resources(),
        history = _rust_action_history(ctx, "test-runner.compile", runner_host_triple),
        presentation = _action_metadata(platforms = [_action_platform("rust", runner_host_triple, usage = "build-tool")]),
        source_files = _action_source_files([runner_source]),
        argv = [_rust_execution_tool(runner_rustc), "--edition", "2021", runner_source, "-o", runner],
        inputs = [runner_source],
        outputs = [runner],
        env = runner_env,
        toolchain_identity = runner_identity + "\x00struo.rust_test.runner.v1",
        identifier = _rust_action_identifier(ctx, "test-runner-rustc"),
    )
    env["STRUO_RUSTDOC_ARGFILE"] = argfile
    build_stdout = library.get("build_script_stdout")
    dependency_stdouts = [path for path in _rust_dep_build_script_outputs(deps) if path != build_stdout]
    if build_stdout or dependency_stdouts:
        env["STRUO_RUSTDOC_EXECUTION_ROOT"] = execution_path(".")
        env["STRUO_RUSTDOC_OUT_ROOT"] = execution_path(".struo/out")
    if build_stdout:
        env["STRUO_RUSTDOC_BUILD_SCRIPT_OUTPUT"] = execution_path(build_stdout)
    if dependency_stdouts:
        env["STRUO_RUSTDOC_DEPENDENCY_BUILD_SCRIPT_OUTPUTS"] = "\n".join([execution_path(path) for path in dependency_stdouts])
    if discovery:
        env["STRUO_TEST_INVENTORY"] = execution_path(provider["test_inventory"])
    srcs = _rust_sources(ctx, _rust_crate_root(ctx, "src/lib.rs"))
    inputs = _unique(
        [runner, argfile] +
        srcs +
        _rust_source_inputs(ctx) +
        search_inputs +
        _rust_native_dep_link_inputs(deps) +
        ([out_dir] if out_dir else []) +
        ([build_stdout] if build_stdout else []) +
        dependency_stdouts +
        _rust_dep_build_script_native_inputs(deps) +
        _rust_bin_exe_inputs(ctx) +
        _rust_extra_inputs(ctx) +
        _rust_data_inputs(ctx) +
        _collect_transitive(deps, "transitive_data", [])
    )
    run_action(
        display_name = "Run Rust doctests · " + ctx["label"]["name"],
        resources = _rust_action_resources(),
        history = _rust_action_history(ctx, "doctest.run", host_triple),
        source_files = _action_source_files(srcs),
        argv = [
            execution_path(runner),
            rustdoc,
            execution_path(results),
            execution_path(log),
            execution_path(native_results),
            ctx["label"]["id"],
            ".",
            # `RUSTC_BOOTSTRAP` for the timing report would let examples use
            # unstable features that `cargo test` rejects.
            "no-report-time",
        ] + _rust_attr(ctx, "args", []),
        inputs = inputs,
        outputs = [provider["test_inventory"]] if discovery else [test_dir],
        clean_paths = [_rust_scratch_dir(ctx) + "/test-home"] + ([provider["test_inventory"]] if discovery else []),
        create_dirs = [test_dir, _rust_scratch_dir(ctx) + "/test-home"],
        env = env,
        cacheable = not discovery and _rust_attr(ctx, "cacheable", True),
        toolchain_identity = identity + linker_identity + "\x00struo.rust_test.doctest.v1",
        identifier = _rust_action_identifier(ctx, "doctest"),
    )
    return provider

def _rust_report_time(ctx):
    return "report-time" if _rust_attr(ctx, "report_time", True) else "no-report-time"

def _rust_test_impl(ctx):
    if _rust_attr(ctx, "doctest", False):
        return _rust_doctest_impl(ctx)
    ctx = _rust_test_crate_ctx(ctx)
    # Cargo places a test binary at `target/<profile>/deps/<name>` with its
    # sibling package binaries at `target/<profile>/<name>`. Integration tests
    # commonly walk up from `env::current_exe()` to find the binary they
    # exercise (`parent(current_exe)/../<name>`), so the test binary is
    # compiled under `deps/` and each declared bin_exe is linked next to it.
    provider = _rust_compile(ctx, "bin", "src/lib.rs", "deps/" + _rust_output_name(ctx, "bin"), test = True, provider_kind = "rust_test")
    test_dir = _test_output_dir(ctx)
    results = test_dir + "/test_results.json"
    log = test_dir + "/rust-libtest.log"
    native_results = test_dir + "/native_results.txt"
    _, _, host_triple = _rustc_toolchain(_rust_target(ctx))
    provider["test_info"] = _rust_test_info(ctx, provider["test_binary"], results, log, native_results, test_dir)

    measured = _rust_coverage_per_test(ctx, warn = True)
    coverage_tools, coverage_sources = None, []
    if measured:
        coverage_rustc, _, coverage_triple = _rustc_toolchain("")
        coverage_tools, coverage_sources = _rust_coverage_configuration(ctx, provider, coverage_rustc, coverage_triple)
    discovery = ctx["verb"] == "test-discovery"
    provider["test_inventory"] = test_dir + "/inventory.json"
    if ctx["verb"] != "test" and not discovery:
        return provider

    target = _rust_target(ctx)
    if target and target != host_triple:
        fail(ctx["label"]["id"] + ": rust_test execution supports the host target only; remove `target` or run the cross-compiled test binary with a platform runner")

    staged_test_binary = provider["test_binary"]
    # A symbolic link keeps one copy of a package binary however many test
    # targets exercise it. Windows needs a privilege to create one, so it
    # keeps a copy.
    link_bin_exes = _struo_normalize_os(host_os()) != "windows"
    staged_bin_exe_paths = []
    for dep in _rust_bin_exe_deps(ctx):
        binary = dep.get("binary")
        name = dep.get("binary_name") or dep.get("crate_name")
        if not binary or not name:
            continue
        staged = declare_output(_rust_declared_output(ctx, name + _rust_output_extension("bin", "")))
        if link_bin_exes:
            link_path(
                binary,
                staged,
                identifier = _rust_action_identifier(ctx, "test-bin-stage:" + name),
                source_files = _action_source_files([binary]),
            )
        else:
            copy_path(
                binary,
                staged,
                inputs = [binary],
                identifier = _rust_action_identifier(ctx, "test-bin-stage:" + name),
                source_files = _action_source_files([binary]),
            )
        staged_bin_exe_paths.append(staged)

    runner_source = declare_output("test/StruoRustTestRunner.rs")
    runner = declare_output("test/struo-rust-test-runner" + _rust_output_extension("bin", ""))
    runner_rustc, runner_identity, runner_host_triple = _rustc_toolchain("")
    write_path(runner_source, _rust_test_runner_source())
    runner_env = _rust_compile_action_env(ctx, runner_host_triple, runner_host_triple)
    _rust_add_rustc_runtime_env(runner_env, runner_rustc, runner_host_triple)
    run_action(
        display_name = "Compile Rust test runner · " + ctx["label"]["name"],
        resources = _rust_action_resources(),
        history = _rust_action_history(ctx, "test-runner.compile", runner_host_triple),
        presentation = _action_metadata(platforms = [_action_platform("rust", runner_host_triple, usage = "build-tool")]),
        source_files = _action_source_files([runner_source]),
        argv = [_rust_execution_tool(runner_rustc), "--edition", "2021", runner_source, "-o", runner],
        inputs = [runner_source],
        outputs = [runner],
        env = runner_env,
        toolchain_identity = runner_identity + "\x00struo.rust_test.runner.v1",
        identifier = _rust_action_identifier(ctx, "test-runner-rustc"),
    )
    if measured:
        _rust_coverage_actions(ctx, provider, coverage_tools, coverage_sources, staged_test_binary, runner, _unique([runner, staged_test_binary] + staged_bin_exe_paths + _rust_bin_exe_inputs(ctx) + _rust_test_package_inputs(ctx) + (provider.get("transitive_data") or [])))
        return provider
    test_env = _rust_test_env(ctx, test_dir)
    if discovery:
        test_env["STRUO_TEST_INVENTORY"] = execution_path(provider["test_inventory"])
    run_action(
        display_name = "Run Rust tests · " + ctx["label"]["name"],
        source_files = _action_source_files(_unique(
            [runner, staged_test_binary] +
            staged_bin_exe_paths +
            _rust_bin_exe_inputs(ctx) +
            _rust_test_package_inputs(ctx) +
            (provider.get("transitive_data") or [])
        )),
        argv = [
            execution_path(runner),
            execution_path(staged_test_binary),
            execution_path(results),
            execution_path(log),
            execution_path(native_results),
            ctx["label"]["id"],
            ".",
            _rust_report_time(ctx),
        ] + _rust_attr(ctx, "args", []) + _rust_test_filter_args(ctx),
        inputs = _unique(
            [runner, staged_test_binary] +
            staged_bin_exe_paths +
            _rust_bin_exe_inputs(ctx) +
            _rust_test_package_inputs(ctx) +
            (provider.get("transitive_data") or [])
        ),
        outputs = [provider["test_inventory"]] if discovery else [test_dir],
        clean_paths = [_rust_scratch_dir(ctx) + "/test-home"] + ([provider["test_inventory"]] if discovery else []),
        create_dirs = [test_dir, _rust_scratch_dir(ctx) + "/test-home"],
        cwd = _rust_test_cwd(ctx),
        env = test_env,
        cacheable = not discovery and _rust_attr(ctx, "cacheable", True),
        toolchain_identity = runner_identity + "\x00struo.rust_test.run.v1",
        identifier = _rust_action_identifier(ctx, "test"),
    )
    return provider

def _rust_crate_impl(ctx):
    provider = _rust_compile(ctx, "rlib", "src/lib.rs", _rust_output_name(ctx, "rlib"))
    provider["package_name"] = _rust_attr(ctx, "package_name", ctx["label"]["name"])
    provider["version"] = _rust_attr(ctx, "version", "")
    provider["source"] = _rust_attr(ctx, "source", "")
    provider["checksum"] = _rust_attr(ctx, "checksum", "")
    return provider

def _rust_proc_macro_impl(ctx):
    provider = _rust_compile(ctx, "proc-macro", "src/lib.rs", _rust_output_name(ctx, "proc-macro"))
    provider["package_name"] = _rust_attr(ctx, "package_name", ctx["label"]["name"])
    provider["version"] = _rust_attr(ctx, "version", "")
    provider["source"] = _rust_attr(ctx, "source", "")
    provider["checksum"] = _rust_attr(ctx, "checksum", "")
    return provider

def _cargo_dependencies_impl(ctx):
    if not _rust_attr(ctx, "_cargo_resolved", False):
        fail(ctx["label"]["id"] + ": cargo_dependencies must be expanded by its graph resolver before analysis")
    # The metadata verb analyzes the target without its dependencies'
    # providers, so only building and testing can resolve them.
    if ctx.get("verb") == "metadata":
        return {"dependency_set": True, "packages": _rust_attr(ctx, "packages", [])}
    resolved = ([dep for dep in ctx["deps"] if dep.get("dependency_set")] or [None])[0]
    if resolved != None:
        deps = resolved["deps"]
        workspace_deps = resolved["workspace_deps"]
        workspace_dev_deps = resolved["workspace_dev_deps"]
        workspace_build_deps = resolved["workspace_build_deps"]
        package_env = resolved["workspace_package_env"]
    else:
        deps = ctx["deps"]
        workspace_deps = _cargo_resolved_workspace_deps(
            deps,
            _rust_attr(ctx, "_cargo_workspace_deps", {}),
            _rust_attr(ctx, "_cargo_workspace_dep_aliases", {}),
        )
        workspace_dev_deps = _cargo_resolved_workspace_deps(
            deps,
            _rust_attr(ctx, "_cargo_workspace_dev_deps", {}),
            _rust_attr(ctx, "_cargo_workspace_dev_dep_aliases", {}),
        )
        workspace_build_deps = _cargo_resolved_workspace_deps(
            deps,
            _rust_attr(ctx, "_cargo_workspace_build_deps", {}),
            _rust_attr(ctx, "_cargo_workspace_build_dep_aliases", {}),
        )
        package_env = _rust_attr(ctx, "_cargo_workspace_package_env", {})
    packages = _rust_attr(ctx, "packages", [])
    if packages:
        deps = _rust_select_dependency_set([{"deps": deps}], packages, ctx["label"]["id"])
        workspace_deps = _cargo_filter_workspace_deps(workspace_deps, deps)
        workspace_dev_deps = _cargo_filter_workspace_deps(workspace_dev_deps, deps)
        workspace_build_deps = _cargo_filter_workspace_deps(workspace_build_deps, deps)
    return {
        "dependency_set": True,
        "deps": deps,
        "packages": packages,
        "workspace_deps": workspace_deps,
        "workspace_dev_deps": workspace_dev_deps,
        "workspace_build_deps": workspace_build_deps,
        "workspace_package_env": package_env,
    }

def _cargo_resolved_metadata(ctx, default_vendor_dir = "third_party/rust/vendor", materialize_sources = False):
    manifest = _package_relative(ctx, _rust_attr(ctx, "manifest", "Cargo.toml"))
    vendor_dir = _trim_trailing_slash(_rust_attr(ctx, "vendor_dir", default_vendor_dir))
    target = _rust_target(ctx)
    metadata_file = _rust_attr(ctx, "metadata_file", "")
    host_metadata_file = _rust_attr(ctx, "host_metadata_file", "")
    local = None
    if metadata_file:
        if target and not host_metadata_file:
            fail(ctx["label"]["id"] + ": host_metadata_file is required when metadata_file is used with an explicit target so procedural macros and build dependencies use the execution-host graph")
        snapshot_host_triple = ""
        if not target or host_metadata_file:
            _, _, snapshot_host_triple = _rustc_toolchain("")
        host_triple = snapshot_host_triple
        metadata = _cargo_resolver_json_file(ctx, metadata_file, "Cargo metadata snapshot")
        _cargo_validate_metadata_snapshot(ctx, metadata, metadata_file, False, snapshot_host_triple)
        _cargo_drop_feature_disabled_deps(metadata)
        host_metadata = _cargo_resolver_json_file(ctx, host_metadata_file, "host Cargo metadata snapshot") if host_metadata_file else None
        if host_metadata != None:
            _cargo_validate_metadata_snapshot(ctx, host_metadata, host_metadata_file, True, snapshot_host_triple)
            _cargo_drop_feature_disabled_deps(host_metadata)
    else:
        rustc, _, host_triple = _rustc_toolchain(target)
        local = _cargo_local_metadata(ctx, manifest, rustc, host_triple)
        if local != None:
            metadata = local["metadata"]
            host_metadata = local["host_metadata"]
        else:
            fail(ctx["label"]["id"] + ": native Cargo dependency selection is disabled; remove vendor_dir so Struo resolves and downloads the dependencies, or set metadata_file to a provenance-bound snapshot included in resolver_inputs")
    lock = local["lock"] if local != None else _cargo_lock_document(ctx, metadata)
    _cargo_attach_locked_checksums(metadata, lock)
    if host_metadata != None:
        _cargo_attach_locked_checksums(host_metadata, lock)
    split_host = _cargo_requires_host_variants(ctx, target, host_triple) or (local != None and local["split_host"])
    resolver_attrs = {
        "vendor_dir": vendor_dir,
        "split_host_variants": split_host,
        "build_script_sources": _rust_attr(ctx, "build_script_sources", {}),
        "bind": _rust_attr(ctx, "bind", {}),
    }
    if target:
        resolver_attrs["target"] = target
    resolver_ctx = {
        "label": ctx["label"],
        "attrs": resolver_attrs,
        "files": ctx.get("files") or {},
        "_inventory_materialized": materialize_sources,
        "locked_packages": metadata["packages"] if local != None else lock.get("package") or [],
    }
    emit_package_ids = local.get("emit_package_ids") if local != None else None
    resolution = _cargo_metadata_resolution(resolver_ctx, metadata, host_metadata, materialize_sources, emit_package_ids = emit_package_ids)
    build = None
    if local != None and local.get("dev_variants"):
        build_emit_package_ids = local.get("build_emit_package_ids")
        build_resolution = _cargo_metadata_resolution(resolver_ctx, local["build_metadata"], local["build_host_metadata"], materialize_sources, emit_package_ids = build_emit_package_ids)
        build = dict(build_resolution, metadata = local["build_metadata"], host_metadata = local["build_host_metadata"], split_host = split_host, emit_package_ids = build_emit_package_ids)
    return {
        "build": build,
        "dev_variants": local.get("dev_variants") if local != None else None,
        "emit_package_ids": emit_package_ids,
        "metadata": metadata,
        "host_metadata": host_metadata,
        "specs": resolution["specs"],
        "workspace_deps": resolution["workspace_deps"],
        "workspace_dev_deps": resolution["workspace_dev_deps"],
        "workspace_build_deps": resolution["workspace_build_deps"],
        "workspace_dep_aliases": resolution["workspace_dep_aliases"],
        "workspace_dev_dep_aliases": resolution["workspace_dev_dep_aliases"],
        "workspace_build_dep_aliases": resolution["workspace_build_dep_aliases"],
        "workspace_package_env": resolution["workspace_package_env"],
        "split_host": split_host,
    }

# Cargo compiles a package a second time for the execution host only when that
# second build would actually differ: when the requested target is not the
# host, explicit target flags exclude host tools, or dependency flags carry a
# panic strategy that a compiler plugin or build script must not inherit.
# Emitting a `-host` twin in every
# other case doubles the work and, worse, splits one package into two crate
# identities, so a build script that mixes a workspace member with a host twin
# of a shared dependency stops type-checking.
def _cargo_requires_host_variants(ctx, target, host_triple):
    shared = ("llvm", "forge") if host_triple in ("x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu", "x86_64-apple-darwin", "aarch64-apple-darwin") else ("llvm",)
    if _rust_codegen_backend(ctx) not in shared or any([value not in shared for value in _rust_attr(ctx, "codegen_backend_overrides", {}).values()]):
        return True
    if target and target != host_triple:
        return True
    if target and _cargo_config_rustflags(ctx)["target"]:
        return True
    flags = _rust_attr(ctx, "dep_rustc_flags", [])
    return _rust_strip_panic_flags(flags) != flags

# Cargo build scripts are the one place a locked package reaches outside the
# Rust toolchain, and `*-sys` packages reach for the same handful of build
# tools. Seeding that list keeps a project buildable without a manifest while
# leaving the set overridable when a package needs something else or a
# repository wants a narrower surface.
_CARGO_BUILD_SCRIPT_TOOLS = ["cmake", "nasm", "perl", "pkg-config", "protoc", "python3"]

def _cargo_build_script_tools(ctx):
    return _rust_attr(ctx, "build_script_tools", _CARGO_BUILD_SCRIPT_TOOLS)

# Cargo reads the extensionless `.cargo/config` first and only falls back to
# `.cargo/config.toml`, so a repository migrating between the two keeps the
# settings Cargo itself applies.
def _cargo_config_document(ctx):
    files = ctx.get("files") or {}
    for path in _CARGO_CONFIG_PATHS:
        content = files.get(path)
        if content != None:
            return toml_decode(content)
    return {}

def _cargo_flag_list(value):
    if type(value) == type(""):
        return value.split()
    return value or []

def _cargo_cfg_tokens(expression):
    tokens = []
    start = 0
    quoted = False
    escaped = False
    for index in range(len(expression)):
        ch = expression[index]
        if quoted:
            if ch == "\"" and not escaped:
                tokens.append(expression[start:index + 1])
                start = index + 1
                quoted = False
            escaped = ch == "\\" and not escaped
        elif ch == "\"":
            quoted = True
            start = index
        elif ch in "(),= \t\r\n":
            if start < index:
                tokens.append(expression[start:index])
            if ch in "(),=":
                tokens.append(ch)
            start = index + 1
    if quoted:
        fail("Unterminated string in Cargo target predicate: " + expression)
    if start < len(expression):
        tokens.append(expression[start:])
    return tokens

def _cargo_cfg_matches(expression, cfg):
    tokens = _cargo_cfg_tokens(expression)
    frames = []
    values = []
    index = 0
    for _ in range(len(tokens) + 1):
        if index >= len(tokens):
            break
        token = tokens[index]
        if index + 1 < len(tokens) and tokens[index + 1] == "(":
            if token not in ("cfg", "all", "any", "not"):
                fail("Unsupported Cargo target predicate: " + expression)
            frames.append((token, values))
            values = []
            index += 2
        elif token == ")":
            if not frames:
                fail("Invalid Cargo target predicate: " + expression)
            op, parent = frames.pop()
            if op in ("cfg", "not") and len(values) != 1:
                fail("Invalid Cargo target predicate: " + expression)
            value = all(values) if op == "all" else any(values) if op == "any" else not values[0] if op == "not" else values[0]
            values = parent
            values.append(value)
            index += 1
        elif token == ",":
            index += 1
        else:
            if index + 2 < len(tokens) and tokens[index + 1] == "=":
                value = json_decode(tokens[index + 2])
                values.append(value in cfg.get(token, []))
                index += 3
            else:
                values.append(token in cfg)
                index += 1
    if frames or len(values) != 1:
        fail("Invalid Cargo target predicate: " + expression)
    return values[0]

def _cargo_config_rustflags(ctx):
    document = _cargo_config_document(ctx)
    encoded = host_env("CARGO_ENCODED_RUSTFLAGS", default = None)
    plain = host_env("RUSTFLAGS", default = None)
    if encoded != None:
        flags = encoded.split("\x1f") if encoded else []
    elif plain != None:
        flags = [part.strip() for part in plain.split(" ") if part.strip()]
    else:
        tables = document.get("target") or {}
        build = _cargo_flag_list((document.get("build") or {}).get("rustflags")) + _cargo_flag_list(host_env("CARGO_BUILD_RUSTFLAGS"))
        target = _rust_target(ctx)
        flags = []
        if ctx.get("_cargo_rustc") != None:
            rustc, host = ctx["_cargo_rustc"]
        else:
            rustc, _, host = _rustc_toolchain(target)
        triple = target or host
        target_env = host_env("CARGO_TARGET_" + _ascii_env_key(triple) + "_RUSTFLAGS")
        if tables or build or target_env:
            triple_flags = _cargo_flag_list((tables.get(triple) or {}).get("rustflags")) + _cargo_flag_list(target_env)
            flags = triple_flags or build
            predicates = sorted([key for key in tables if key.startswith("cfg(") and (tables[key] or {}).get("rustflags")])
            if predicates:
                # Cargo probes with the initial flags, then repeats once if
                # matching cfg tables changed them. Return the probed flags.
                for turn in range(2):
                    cfg = {}
                    if ctx.get("_cargo_rustc") != None and any([flag.startswith("@") for flag in flags]):
                        _diagnostic_fail("cargo.rustflags_response_file", "rustflags", "Cargo graph cfg discovery cannot cache opaque rustc response files", "Inline the response file arguments in Cargo build or target rustflags so the cfg probe inputs are tracked.")
                    argv = [rustc, "--print", "cfg"] + _rust_target_args(target) + flags
                    output = host_cached_command(argv, inputs = []) if ctx.get("_cargo_rustc") != None else host_command(argv)
                    for line in output.split("\n"):
                        parts = line.split("=", 1)
                        if line:
                            cfg.setdefault(parts[0], []).append(json_decode(parts[1]) if len(parts) == 2 else True)
                    matched = [] + triple_flags
                    for key in predicates:
                        if _cargo_cfg_matches(key, cfg):
                            matched.extend(_cargo_flag_list(tables[key]["rustflags"]))
                    matched = matched or build
                    if matched == flags or turn == 1:
                        break
                    flags = matched
    # An explicit target, even the host triple, isolates build tools from
    # target flags. Without it Cargo applies the same flags to every role.
    return {"target": flags, "host": [] if _rust_target(ctx) else flags}

# Cargo applies its configuration's `[env]` table to every process it starts,
# so a repository can pin something like the libtest thread count for its own
# test suite. A value marked `relative` is a path resolved against the
# directory holding the `.cargo` folder.
def _cargo_config_env(ctx):
    entries = _cargo_config_document(ctx).get("env")
    if type(entries) != type({}):
        return {}
    package = ctx["label"]["package"]
    env = {}
    for key, value in entries.items():
        if type(value) == type(""):
            env[key] = value
        elif type(value) == type({}):
            raw = value.get("value")
            if type(raw) == type(""):
                if value.get("relative") and not _is_absolute_path(raw):
                    raw = _rust_execution_absolute((package + "/" if package else "") + raw)
                env[key] = raw
    return env

# Cargo builds with the `dev` profile, and builds test targets with the `test`
# profile, which inherits `dev`. Within a profile Cargo layers the profile
# itself, then `build-override` for crates compiled for the execution host,
# then `package."*"` for packages outside the workspace, then
# `package.<name>` and `package."<name>@<version>"`. `.cargo/config.toml`
# profiles merge field by field over the manifest's.
# Cargo's built-in `release` profile. The `dev` profile's defaults are the
# ones `_cargo_profile_rustc_flags` assumes for missing keys.
_CARGO_RELEASE_PROFILE = {"opt-level": 3, "debug": False, "debug-assertions": False, "overflow-checks": False}

# The `release` configuration token selects Cargo's `release` profile, as
# `--release` does, for every target including tests.
def _cargo_profile(ctx, name = "dev"):
    release = "release" in _configuration_tokens(ctx, [])
    profile = dict(_CARGO_RELEASE_PROFILE) if release else {}
    if "_cargo_manifest_profile" in ctx:
        manifest_document = {"profile": ctx["_cargo_manifest_profile"]}
    else:
        manifest = (ctx.get("files") or {}).get(_rust_attr(ctx, "manifest", "Cargo.toml"))
        manifest_document = toml_decode(manifest) if manifest != None else {}
    documents = [manifest_document, _cargo_config_document(ctx)]
    for profile_name in (["release"] if release else ["dev", "test"] if name == "test" else ["dev"]):
        for document in documents:
            table = (document.get("profile") or {}).get(profile_name)
            if type(table) == type({}):
                profile = _cargo_merge_profile(profile, table)
    return profile

def _cargo_merge_profile(base, override):
    merged = {}
    for key, value in base.items():
        merged[key] = value
    for key, value in override.items():
        if type(value) == type({}) and type(merged.get(key)) == type({}):
            merged[key] = _cargo_merge_profile(merged[key], value)
        else:
            merged[key] = value
    return merged

_CARGO_PROFILE_KEYS = ("opt-level", "debug", "debug-assertions", "overflow-checks", "codegen-units", "lto", "strip")

def _cargo_package_profile(profile, name, host, workspace_member, version = ""):
    settings = {}
    def apply(layer):
        for key in _CARGO_PROFILE_KEYS:
            if key in layer:
                settings[key] = layer[key]
    apply(profile)
    packages = profile.get("package") or {}
    if host:
        # Cargo's built-in `build-override` leaves crates compiled for the
        # execution host unoptimized and without debug info. Cargo builds a
        # workspace proc macro twice, as its own target and as a dependency,
        # and its dependents load the second, so Struo's single proc-macro
        # target takes these settings.
        for key in ("opt-level", "codegen-units", "lto"):
            if key in settings:
                settings.pop(key)
        settings["debug"] = False
        apply(profile.get("build-override") or {})
    if not workspace_member:
        apply(packages.get("*") or {})
    apply(packages.get(name) or {})
    if version:
        apply(packages.get(name + "@" + version) or {})
    return settings

_CARGO_DEBUGINFO = {
    "true": "2",
    "false": "0",
    "none": "0",
    "limited": "1",
    "full": "2",
}

# The rustc flags Cargo passes for a profile. An opt-level or debug assertion
# setting equal to rustc's own default emits nothing. `debug` always emits
# `-Cdebuginfo`, defaulting to the dev profile's full debug info, so build
# scripts see the matching `DEBUG`.
def _cargo_profile_rustc_flags(settings):
    flags = []
    opt_level = str(settings.get("opt-level", 0))
    if opt_level != "0":
        flags.append("-Copt-level=" + opt_level)
    debug = settings.get("debug", True)
    key = str(debug).lower() if type(debug) == type(True) else str(debug)
    flags.append("-Cdebuginfo=" + _CARGO_DEBUGINFO.get(key, key))
    debug_assertions = settings.get("debug-assertions", True)
    if debug_assertions != (opt_level == "0"):
        flags.append("-Cdebug-assertions=" + ("on" if debug_assertions else "off"))
    overflow_checks = settings.get("overflow-checks", True)
    if overflow_checks != debug_assertions:
        flags.append("-Coverflow-checks=" + ("on" if overflow_checks else "off"))
    if "codegen-units" in settings:
        flags.append("-Ccodegen-units=" + str(settings["codegen-units"]))
    if "strip" in settings:
        strip = settings["strip"]
        flags.append("-Cstrip=" + ("symbols" if strip == True else "none" if strip == False else strip))
    # Without LTO, Cargo keeps LLVM bitcode out of objects, which roughly
    # halves their size.
    if settings.get("lto", False) in (False, "false"):
        flags.append("-Cembed-bitcode=no")
    return flags

def _cargo_shared_attrs(ctx):
    if ctx.get("_cargo_shared_attrs") != None:
        return ctx["_cargo_shared_attrs"]
    return {
        "build_script_tools": _cargo_build_script_tools(ctx),
        "build_script_jobs": _rust_attr(ctx, "build_script_jobs", 4),
        "cargo_config_env": _cargo_config_env(ctx),
        "rustflags": _cargo_config_rustflags(ctx),
        "frontend_threads": _rust_attr(ctx, "frontend_threads", 1),
        "codegen_backend": _rust_codegen_backend(ctx),
        "codegen_backend_overrides": {name: _rust_codegen_backend_path(ctx, backend) for name, backend in _rust_attr(ctx, "codegen_backend_overrides", {}).items()},
    }

def _cargo_apply_shared_attrs(attrs, shared):
    _cargo_codegen_attrs(attrs, shared)
    if shared.get("frontend_threads", 1) != 1:
        attrs["frontend_threads"] = shared["frontend_threads"]
    if shared["build_script_tools"] and attrs.get("build_script"):
        attrs["build_script_tools"] = shared["build_script_tools"]
    if attrs.get("build_script"):
        attrs["build_script_jobs"] = shared["build_script_jobs"]
    if shared["cargo_config_env"]:
        attrs["cargo_config_env"] = shared["cargo_config_env"]
    attrs["_cargo_build_script_flags"] = shared["rustflags"]["host"]
    return attrs

def _cargo_resolver_target_specs(ctx, specs):
    shared = _cargo_shared_attrs(ctx)
    profile = _cargo_profile(ctx)
    targets = []
    for spec in specs:
        attrs = _cargo_apply_shared_attrs(_cargo_copy_attrs(spec.get("attrs") or {}), shared)
        settings = _cargo_package_profile(profile, attrs.get("package_name") or "", spec.get("kind") == "rust_proc_macro" or spec.get("host_tool"), False, attrs.get("version") or "")
        _cargo_profile_debug_attrs(attrs, settings)
        profile_flags = _cargo_profile_rustc_flags(settings)
        if profile_flags:
            attrs["_cargo_profile_flags"] = profile_flags
        attrs["rustc_flags"] = shared["rustflags"]["host" if spec.get("kind") == "rust_proc_macro" or spec.get("host_tool") else "target"] + _cargo_spec_rustc_flags(ctx, spec)
        target = {
            "name": spec["name"],
            "kind": spec["kind"],
            "deps": spec.get("deps") or [],
            "srcs": spec.get("srcs") or [],
            "attrs": attrs,
        }
        build_deps = spec.get("build_deps") or []
        if build_deps:
            target["dependencies"] = {"build_deps": build_deps}
        targets.append(target)
    return targets

def _cargo_workspace_dependency_names(metadata, id_to_target_name, id_to_host_name = None, ctx = {}):
    packages = metadata.get("packages") or []
    nodes = _cargo_resolve_nodes(metadata)
    workspace_package_ids = _cargo_workspace_member_ids(metadata, packages)
    dependencies = {}
    dev_dependencies = {}
    build_dependencies = {}
    aliases = {}
    dev_aliases_by_package = {}
    build_aliases_by_package = {}
    package_env = {}
    for package in packages:
        if not workspace_package_ids.get(package.get("id")):
            continue
        if package.get("version") != None:
            package_env[package["name"]] = _cargo_workspace_package_env(package, ctx)
        node = nodes.get(package.get("id")) or {}
        external_deps = [
            dep
            for dep in node.get("deps") or []
            if not workspace_package_ids.get(dep.get("pkg"))
        ]
        dep_refs, package_aliases = _cargo_metadata_deps({"deps": external_deps}, id_to_target_name, False, True)
        target_names = [_cargo_ref_name(dep_ref) for dep_ref in dep_refs]
        dependencies[package["name"]] = target_names
        dev_refs, dev_aliases = _cargo_metadata_dep_refs({"deps": external_deps}, id_to_target_name, False, False, include_dev = True)
        dev_names = [
            _cargo_ref_name(dep_ref)
            for dep_ref in dev_refs
            if _cargo_ref_name(dep_ref) not in target_names
        ]
        if dev_names:
            dev_dependencies[package["name"]] = dev_names
        build_refs, build_aliases = _cargo_metadata_build_deps({"deps": external_deps}, id_to_host_name or id_to_target_name)
        build_names = [_cargo_ref_name(dep_ref) for dep_ref in build_refs]
        if build_names:
            build_dependencies[package["name"]] = build_names
        # Each role keeps its own rename map: without host splitting a normal
        # and a build use of one package share a generated target name, and
        # Cargo lets each role rename the package independently.
        aliases[package["name"]] = _cargo_role_aliases(package_aliases, target_names)
        dev_aliases_by_package[package["name"]] = _cargo_role_aliases(dev_aliases, dev_names)
        build_aliases_by_package[package["name"]] = _cargo_role_aliases(build_aliases, build_names)
    return {
        "deps": dependencies,
        "dev_deps": dev_dependencies,
        "build_deps": build_dependencies,
        "dep_aliases": aliases,
        "dev_dep_aliases": dev_aliases_by_package,
        "build_dep_aliases": build_aliases_by_package,
        "package_env": package_env,
    }

# A package directory inside the workspace, such as a path dependency the
# workspace excludes, spelled relative to it so the graph stays the same in
# every checkout. Directories elsewhere, such as Cargo's registry, stay as
# they are.
def _cargo_workspace_relative_root(ctx, path):
    relative = _cargo_workspace_relative_path(ctx, path)
    return path if relative == None else relative

def _cargo_workspace_comparison_path(path):
    return _cargo_comparison_path(path) if host_os() == "windows" else path

def _cargo_workspace_package_root(package):
    return _parent_dir(_cargo_workspace_comparison_path(package.get("manifest_path") or ""))

def _cargo_workspace_relative_path(ctx, path):
    workspace = workspace_root()
    root = _cargo_workspace_comparison_path(workspace)
    compared = _cargo_workspace_comparison_path(path)
    if not root or not (compared.startswith("/") or (host_os() == "windows" and _is_absolute_path(compared))):
        return None
    prefix = root.rstrip("/") + "/"
    if compared != root and not compared.startswith(prefix):
        memo = ctx.get("_cargo_path_memo", {})
        if "canonical_root" not in memo:
            memo["canonical_root"] = _cargo_workspace_comparison_path(_cargo_local_canonical_path(workspace))
        root = memo["canonical_root"]
        prefix = root.rstrip("/") + "/"
    if root and compared == root:
        return "."
    if root and compared.startswith(prefix):
        return compared[len(prefix):]
    return None

# The package-level part of Cargo's compile environment. The manifest directory
# is kept workspace-relative so the resolved graph stays machine-independent.
def _cargo_workspace_package_env(package, ctx = {}):
    manifest_dir = _cargo_workspace_relative_root(ctx, _cargo_workspace_package_root(package))
    env = _cargo_rustc_env(package, {}, manifest_dir)
    env.pop("CARGO_CRATE_NAME")
    return env

def _cargo_role_aliases(role_aliases, target_names):
    return {
        target_name: role_aliases[target_name]
        for target_name in target_names
        if role_aliases.get(target_name) != None
    }

def _cargo_require_resolver_file(ctx, attr_name, default):
    path = _rust_attr(ctx, attr_name, default)
    key = path[2:] if path.startswith("./") else path
    if key not in ctx["files"]:
        fail(ctx["label"]["id"] + ": Cargo " + attr_name + " `" + path + "` must be included in resolver_inputs, or srcs when resolver_inputs is omitted")

def _cargo_resolver_file(ctx, path, description):
    key = path[2:] if path.startswith("./") else path
    content = (ctx.get("files") or {}).get(key)
    if content == None:
        fail(ctx["label"]["id"] + ": " + description + " `" + path + "` must be included in resolver_inputs, or srcs when resolver_inputs is omitted")
    return content

def _cargo_resolver_json_file(ctx, path, description):
    return json_decode(_cargo_resolver_file(ctx, path, description))

def _cargo_snapshot_selection(ctx, host, host_triple):
    target = _rust_attr(ctx, "target", "")
    return {
        "features": sorted(_unique(_rust_attr(ctx, "features", []))),
        "all_features": _rust_attr(ctx, "all_features", False),
        "no_default_features": _rust_attr(ctx, "no_default_features", False),
        "target": target,
        "host": host,
        "host_triple": host_triple if host or not target else "",
    }

def _cargo_snapshot_inputs(ctx):
    attrs = ctx.get("attrs") or ctx.get("attr") or {}
    metadata_file = attrs.get("metadata_file") or ""
    host_metadata_file = attrs.get("host_metadata_file") or ""
    return _resolver_snapshot_inputs(ctx.get("files") or {}, [metadata_file, host_metadata_file])

def _cargo_validate_metadata_snapshot(ctx, metadata, path, host, host_triple):
    binding = metadata.get("struo_snapshot")
    if type(binding) != type({}):
        fail(ctx["label"]["id"] + ": Cargo metadata snapshot `" + path + "` has no struo_snapshot provenance")
    expected_inputs = _cargo_snapshot_inputs(ctx)
    bound_inputs = binding.get("inputs")
    if type(bound_inputs) != type({}) or sorted(bound_inputs.keys()) != sorted(expected_inputs.keys()):
        fail(ctx["label"]["id"] + ": Cargo metadata snapshot `" + path + "` input set does not match resolver_inputs")
    for input_path, content in expected_inputs.items():
        if bound_inputs.get(input_path) != content:
            fail(ctx["label"]["id"] + ": Cargo metadata snapshot `" + path + "` is stale relative to `" + input_path + "`")
    expected_selection = _cargo_snapshot_selection(ctx, host, host_triple)
    selection = binding.get("selection")
    if type(selection) != type({}):
        fail(ctx["label"]["id"] + ": Cargo metadata snapshot `" + path + "` has no feature and target selection provenance")
    for key, value in expected_selection.items():
        actual = selection.get(key)
        if key == "features":
            actual = sorted(_unique(actual or []))
        if actual != value:
            fail(ctx["label"]["id"] + ": Cargo metadata snapshot `" + path + "` selection `" + key + "` does not match the target")

def _cargo_lock_document(ctx, metadata = None):
    path = _rust_attr(ctx, "lockfile", "Cargo.lock")
    files = ctx.get("files") or {}
    key = path[2:] if path.startswith("./") else path
    content = files.get(key)
    if content == None and metadata != None:
        workspace_root = metadata.get("workspace_root") or ""
        resolved_path = workspace_root + "/Cargo.lock" if workspace_root else ""
        if resolved_path and host_file_exists(resolved_path):
            content = host_file_read(resolved_path)
    if content == None:
        fail(ctx["label"]["id"] + ": Cargo did not produce lockfile `" + path + "` while resolving package dependencies")
    return toml_decode(content)

def _cargo_attach_locked_checksums(metadata, lock):
    locked_packages = {}
    for package in lock.get("package") or []:
        key = _cargo_key([package.get("name") or "", package.get("version") or "", package.get("source") or ""])
        locked_packages[key] = package
    for package in metadata.get("packages") or []:
        source = package.get("source")
        if source == None:
            continue
        key = _cargo_key([package.get("name") or "", package.get("version") or "", package.get("source") or ""])
        locked = locked_packages.get(key)
        if locked == None:
            fail("Cargo metadata package `" + (package.get("name") or "") + "` " + (package.get("version") or "") + " from `" + source + "` is absent from the authoritative Cargo.lock")
        checksum = locked.get("checksum")
        if checksum == None and lock.get("version", 1) == 1:
            checksum_key = "checksum " + package["name"] + " " + package["version"] + " (" + source + ")"
            checksum = (lock.get("metadata") or {}).get(checksum_key)
        if source.startswith("registry+") and checksum == None:
            fail("Cargo.lock registry package `" + (package.get("name") or "") + "` " + (package.get("version") or "") + " has no checksum")
        if checksum != None:
            package["checksum"] = checksum

_CARGO_MEMBER_SET_MAPS = [
    "_cargo_workspace_deps",
    "_cargo_workspace_dev_deps",
    "_cargo_workspace_build_deps",
    "_cargo_workspace_dep_aliases",
    "_cargo_workspace_dev_dep_aliases",
    "_cargo_workspace_build_dep_aliases",
    "_cargo_workspace_package_env",
]

def _cargo_dependency_set_attrs(resolved):
    return {
        "_cargo_resolved": True,
        "_cargo_workspace_deps": resolved["workspace_deps"],
        "_cargo_workspace_dev_deps": resolved["workspace_dev_deps"],
        "_cargo_workspace_build_deps": resolved["workspace_build_deps"],
        "_cargo_workspace_dep_aliases": resolved["workspace_dep_aliases"],
        "_cargo_workspace_dev_dep_aliases": resolved["workspace_dev_dep_aliases"],
        "_cargo_workspace_build_dep_aliases": resolved["workspace_build_dep_aliases"],
        "_cargo_workspace_package_env": resolved["workspace_package_env"],
    }

# Each workspace package gets sets of its own, so a crate waits only for the
# packages it links, and building one crate skips the rest of the lockfile.
# Development dependencies are in a second set that only tests use.
def _cargo_member_sets(ctx, members, attrs = None):
    if _rust_attr(ctx, "packages", []):
        return []
    owner = ctx["label"]["name"]
    sets = []
    for package in sorted(members):
        for dev in [False, True]:
            selected = {"_affected_deps": ["./" + owner]}
            refs = []
            for name in _CARGO_MEMBER_SET_MAPS if attrs != None else []:
                values = attrs[name].get(package)
                if "_dev_" in name and not dev:
                    values = None
                selected[name] = {package: values} if values != None else {}
                if name.endswith("_deps"):
                    refs.extend(["./" + dep for dep in values or []])
            if attrs != None:
                selected["_cargo_workspace_deps"] = {package: attrs["_cargo_workspace_deps"].get(package) or []}
                selected["_cargo_resolved"] = True
            sets.append({
                "name": owner + "-" + package + ("-dev" if dev else ""),
                "kind": "cargo_dependency_set",
                "deps": _unique(refs),
                "attrs": selected,
            })
    return sets

def _cargo_member_set_dependents(ctx, members):
    if _rust_attr(ctx, "packages", []):
        return []
    owner = ctx["label"]["name"]
    return [
        {"attr": "cargo_package", "kinds": ["rust_test"], "targets": {package: "./" + owner + "-" + package + "-dev" for package in members}},
        {"attr": "cargo_package", "targets": {package: "./" + owner + "-" + package for package in members}},
    ]

def _cargo_dependencies_resolver(ctx):
    _cargo_require_resolver_file(ctx, "manifest", "Cargo.toml")
    graph = _cargo_graph_resolver(ctx, dependency_set = True)
    if graph != None:
        return graph
    metadata_file = _rust_attr(ctx, "metadata_file", "")
    host_metadata_file = _rust_attr(ctx, "host_metadata_file", "")
    if metadata_file:
        _cargo_resolver_file(ctx, metadata_file, "Cargo metadata snapshot")
    if host_metadata_file:
        _cargo_resolver_file(ctx, host_metadata_file, "host Cargo metadata snapshot")
    resolved = _cargo_resolved_metadata(ctx)
    targets = _cargo_resolver_target_specs(ctx, resolved["specs"])
    attrs = _cargo_dependency_set_attrs(resolved)
    members = _unique([package for name in _CARGO_MEMBER_SET_MAPS for package in attrs[name]])
    return {
        "targets": _cargo_split_build_scripts(targets) + _cargo_member_sets(ctx, members, attrs),
        "roots": [target["name"] for target in targets],
        "attrs": attrs,
        "dependents": _cargo_member_set_dependents(ctx, members),
    }

def _cargo_ref_name(ref):
    if ref.startswith("./"):
        return ref[2:]
    parts = ref.split("/")
    return parts[len(parts) - 1]

def _cargo_copy_attrs(attrs):
    out = {}
    for key, value in (attrs or {}).items():
        out[key] = value
    return out

def _rust_strip_codegen_flags(flags, names):
    out = []
    index = 0
    for _ in range(len(flags) + 1):
        if index >= len(flags):
            break
        flag = flags[index]
        taken = flags[index:index + 2] if flag in ("-C", "--codegen") else [flag]
        index += len(taken)
        if not any([_rust_codegen_flag(taken, name) for name in names]):
            out.extend(taken)
    return out

def _rust_strip_panic_flags(flags):
    return _rust_strip_codegen_flags(flags, ["panic"])

def _cargo_spec_rustc_flags(ctx, spec):
    # Match the panic strategy of the final binary for target crates; proc-macro
    # and host-tool crates are loaded by the compiler itself and must keep the
    # default unwind strategy, so the panic flag is stripped for them. They only
    # run during the build, and every crate that uses one waits for it, so like
    # Cargo's `build-override` they take no optimization settings either.
    flags = _rust_attr(ctx, "dep_rustc_flags", [])
    if not flags:
        return []
    if spec.get("kind") == "rust_proc_macro" or spec.get("host_tool"):
        return _rust_strip_codegen_flags(flags, ["panic", "opt-level", "codegen-units", "lto"])
    return flags

def _cargo_provider_target_name(provider):
    label_id = provider.get("label_id") or ""
    if not label_id:
        return ""
    parts = label_id.split("/")
    return parts[len(parts) - 1]

def _cargo_resolved_workspace_deps(deps, workspace_dependency_names, workspace_aliases):
    providers_by_name = {}
    for provider in deps:
        name = _cargo_provider_target_name(provider)
        if name:
            providers_by_name[name] = provider
    out = {}
    for package, target_names in workspace_dependency_names.items():
        package_deps = []
        seen = {}
        aliases = workspace_aliases.get(package) or {}
        for target_name in target_names:
            provider = providers_by_name.get(target_name)
            if provider == None:
                fail("Cargo workspace package `" + package + "` references generated dependency `" + target_name + "`, but its provider is missing")
            alias = aliases.get(target_name)
            if alias:
                provider = _cargo_provider_with_extern_name(provider, alias)
            _rust_append_unique_dep(package_deps, seen, provider)
        out[package] = package_deps
    return out

def _cargo_provider_with_extern_name(provider, extern_name):
    out = {}
    for key, value in provider.items():
        out[key] = value
    out["extern_name"] = extern_name
    return out

def _cargo_filter_workspace_deps(workspace_deps, deps):
    allowed = {}
    for dep in deps:
        allowed[_rust_dep_identity(dep)] = True
    out = {}
    for package, package_deps in workspace_deps.items():
        filtered = []
        seen = {}
        for dep in package_deps:
            if _rust_dep_identity(dep) in allowed:
                _rust_append_unique_dep(filtered, seen, dep)
        out[package] = filtered
    return out

def _trim_trailing_slash(value):
    if _ends_with(value, "/"):
        return value[:len(value) - 1]
    return value

def _cargo_key(parts):
    return "\x00".join(parts)

def _cargo_source_suffix(source):
    out = []
    for ch in source.elems():
        code = ord(ch)
        if (code >= ord("a") and code <= ord("z")) or (code >= ord("A") and code <= ord("Z")) or (code >= ord("0") and code <= ord("9")) or ch == "_" or ch == "-" or ch == ".":
            out.append(ch)
        else:
            out.append("_")
    return "".join(out)

def _cargo_duplicate_counts(packages, workspace_member_ids = {}):
    counts = {}
    for package in packages:
        if workspace_member_ids.get(package.get("id")):
            continue
        key = _cargo_key([package["name"], package["version"]])
        counts[key] = counts.get(key, 0) + 1
    return counts

def _cargo_target_name(package, duplicate_counts, target = ""):
    base = package["name"] + "-" + package["version"]
    key = _cargo_key([package["name"], package["version"]])
    if duplicate_counts.get(key, 0) > 1:
        base += "-" + _cargo_source_suffix(package.get("source") or "")
    if target:
        base += "-" + _cargo_source_suffix(target)
    return base

def _cargo_comparison_path(path):
    path = path.replace("\\", "/")
    # Only comparisons discard verbatim prefixes; filesystem paths keep them.
    if path.startswith("//?/UNC/"):
        return "//" + path[len("//?/UNC/"):]
    if path.startswith("//?/") and path[5:7] == ":/" and path[4] in "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ":
        return path[4:]
    return path

def _cargo_package_root(package):
    manifest = (package.get("manifest_path") or "").replace("\\", "/")
    if manifest:
        return _parent_dir(manifest)
    return ""

def _cargo_source_rel(package, target):
    src = _cargo_comparison_path(target.get("src_path") or "")
    root = _cargo_comparison_path(_cargo_package_root(package))
    prefix = root + "/"
    if root and src.startswith(prefix):
        return src[len(prefix):]
    return "src/lib.rs"

def _cargo_package_source_globs(source_root):
    return [source_root + "/**/*"]

# The coverage sources one generated test can account for. The isolated LLVM
# collector requires every listed source in the test binary, and a workspace
# forwards one list to every package's tests, so a pattern inside a workspace
# package the binary doesn't link (its own package, its normal and dev
# dependencies, and theirs) is dropped. Patterns outside every package root
# are kept. The walk reads Cargo's resolve graph, not the emitted specs, and
# package roots come from the workspace's manifests (`directories`), since a
# graph resolution emits one package at a time with only its dependencies.
def _cargo_compiled_coverage_sources(package_id, roots, directories, nodes, sources):
    linked = {}
    stack = [package_id]
    first = True
    for _ in range(len(roots) + 1):
        if not stack:
            break
        current = stack
        stack = []
        for member in current:
            if linked.get(member) or member not in roots:
                continue
            linked[member] = True
            for dep in (nodes.get(member) or {}).get("deps") or []:
                if _cargo_dep_is_runtime(dep) or (first and _cargo_dep_is_dev(dep)):
                    stack.append(dep.get("pkg"))
        first = False
    linked_roots = {roots[member]: True for member in linked}
    kept = []
    for pattern in sources:
        owner = ""
        for root in directories + roots.values():
            if pattern.startswith(root + "/") and len(root) > len(owner):
                owner = root
        if not owner or linked_roots.get(owner):
            kept.append(pattern)
    return kept

def _cargo_library_target(package):
    for target in package.get("targets") or []:
        if "proc-macro" in (target.get("kind") or []) or "proc-macro" in (target.get("crate_types") or []):
            return target
    for target in package.get("targets") or []:
        kinds = target.get("kind") or []
        crate_types = target.get("crate_types") or []
        if "lib" in kinds or "rlib" in crate_types or "lib" in crate_types:
            return target
    return None

def _cargo_build_script_target(package):
    for target in package.get("targets") or []:
        if "custom-build" in (target.get("kind") or []):
            return target
    return None

def _cargo_kind_for_target(target):
    if "proc-macro" in (target.get("kind") or []) or "proc-macro" in (target.get("crate_types") or []):
        return "rust_proc_macro"
    return "rust_crate"

def _cargo_package_is_proc_macro(package):
    target = _cargo_library_target(package)
    if target == None:
        return False
    return _cargo_kind_for_target(target) == "rust_proc_macro"

def _cargo_host_variant_name(package, duplicate_counts, target = ""):
    return _cargo_target_name(package, duplicate_counts, target) + "-host"

def _cargo_host_dependency_ids(packages, nodes, host_nodes = None, workspace_member_ids = {}, duplicate_counts = None):
    if duplicate_counts == None:
        duplicate_counts = _cargo_duplicate_counts(packages, workspace_member_ids)
    package_by_id, _ = _cargo_package_indexes(packages, duplicate_counts, workspace_member_ids)
    if host_nodes == None:
        host_nodes = nodes
    needed = {}
    stack = []
    for package in packages:
        package_id = package.get("id")
        if not package_id:
            continue
        if _cargo_package_is_proc_macro(package):
            stack.append(package_id)
        node = nodes.get(package_id) or {}
        # A package compiled only for the host, such as a proc macro's
        # dev-dependency, links its dependencies' host variants.
        if node.get("_graph_host_only", False):
            for dep in (host_nodes.get(package_id) or node).get("deps") or []:
                if _cargo_dep_is_runtime(dep) and package_by_id.get(dep.get("pkg")) != None:
                    stack.append(dep.get("pkg"))
        if _cargo_build_script_target(package) != None:
            for dep in node.get("deps") or []:
                if _cargo_dep_is_build(dep):
                    dep_id = dep.get("pkg")
                    dep_package = package_by_id.get(dep_id)
                    if dep_package != None:
                        stack.append(dep_id)
    for _ in range(len(packages) + 1):
        if len(stack) == 0:
            break
        current = stack
        stack = []
        for package_id in current:
            package = package_by_id.get(package_id)
            if package == None or package_id in needed:
                continue
            needed[package_id] = True
            node = host_nodes.get(package_id) or nodes.get(package_id) or {}
            include_build = _cargo_build_script_target(package) != None
            for dep in node.get("deps") or []:
                if not _cargo_dep_is_runtime(dep) and not (include_build and _cargo_dep_is_build(dep)):
                    continue
                dep_id = dep.get("pkg")
                dep_package = package_by_id.get(dep_id)
                if dep_package != None and dep_id not in needed:
                    stack.append(dep_id)
    return needed

def _cargo_dependency_name_maps(packages, duplicate_counts, host_dependency_ids, target = "", workspace_member_ids = {}, split_host = True):
    target_names = {}
    host_names = {}
    for package in packages:
        package_id = package.get("id")
        if workspace_member_ids.get(package_id) or not package_id:
            continue
        target_name = _cargo_target_name(package, duplicate_counts, target)
        target_names[package_id] = target_name
        if not split_host or _cargo_package_is_proc_macro(package) or package.get("_graph_share_host", False):
            host_names[package_id] = target_name
        elif host_dependency_ids.get(package_id):
            host_names[package_id] = _cargo_host_variant_name(package, duplicate_counts, target)
    return (target_names, host_names)

def _cargo_package_indexes(packages, duplicate_counts, workspace_member_ids = {}):
    by_id = {}
    id_to_target_name = {}
    for package in packages:
        package_id = package.get("id")
        if not package_id:
            continue
        by_id[package_id] = package
        if not workspace_member_ids.get(package_id):
            id_to_target_name[package_id] = _cargo_target_name(package, duplicate_counts)
    return (by_id, id_to_target_name)

def _cargo_resolve_nodes(metadata):
    nodes = {}
    resolve = metadata.get("resolve") or {}
    for node in resolve.get("nodes") or []:
        nodes[node.get("id")] = node
    return nodes

def _cargo_dep_key(name):
    return name.replace("-", "_")

# A metadata snapshot keeps every optional dependency in `deps`, enabled or
# not; the node's `features` decide which ones Cargo compiles. An optional
# dependency is enabled by its implicit feature, a `dep:name` entry, or a
# non-weak `name/feature` entry of an enabled feature. Disabled edges are
# removed and packages no workspace member reaches anymore are dropped.
def _cargo_drop_feature_disabled_deps(metadata):
    packages = metadata.get("packages") or []
    package_by_id = {package.get("id"): package for package in packages}
    resolve = metadata.get("resolve") or {}
    nodes = resolve.get("nodes") or []
    pruned = False
    for node in nodes:
        package = package_by_id.get(node.get("id")) or {}
        required = {}
        optional = {}
        for dependency in package.get("dependencies") or []:
            key = _cargo_dep_key(dependency.get("rename") or dependency.get("name") or "")
            if dependency.get("optional"):
                optional[key] = True
            else:
                required[key] = True
        if not optional:
            continue
        declared = package.get("features") or {}
        enabled = {}
        for feature in node.get("features") or []:
            enabled[_cargo_dep_key(feature)] = True
            for entry in declared.get(feature) or []:
                if entry.startswith("dep:"):
                    enabled[_cargo_dep_key(entry[len("dep:"):])] = True
                elif "/" in entry:
                    name = entry.split("/")[0]
                    if not name.endswith("?"):
                        enabled[_cargo_dep_key(name)] = True
        disabled = {
            key: True
            for key in optional.keys()
            if not required.get(key) and not enabled.get(key)
        }
        if not disabled:
            continue
        pruned = True
        node["deps"] = [dep for dep in node.get("deps") or [] if not disabled.get(_cargo_dep_key(dep.get("name") or ""))]
        kept = {dep.get("pkg"): True for dep in node["deps"]}
        node["dependencies"] = [dep for dep in node.get("dependencies") or [] if kept.get(dep)]
    if not pruned:
        return

    by_id = {node.get("id"): node for node in nodes}
    reachable = {}
    stack = list(_cargo_workspace_member_ids(metadata, packages).keys())
    for _ in range(len(nodes) + 1):
        if not stack:
            break
        current = stack
        stack = []
        for package_id in current:
            if package_id in reachable:
                continue
            reachable[package_id] = True
            for dep in (by_id.get(package_id) or {}).get("deps") or []:
                if dep.get("pkg") not in reachable:
                    stack.append(dep.get("pkg"))
    resolve["nodes"] = [node for node in nodes if reachable.get(node.get("id"))]
    metadata["packages"] = [package for package in packages if reachable.get(package.get("id"))]

# The host-platform graph misses proc macros and build scripts that only the
# target platform reaches, such as a proc macro behind a wasm-only dependency.
# Cargo still compiles them for the host and unifies their features with the
# other host units, so the host-context view of the target graph is merged in.
def _cargo_with_target_host_context(nodes, host_nodes):
    merged = dict(host_nodes)
    for package_id, node in nodes.items():
        extra = node.get("_struo_host")
        if extra == None:
            continue
        base = host_nodes.get(package_id)
        if base == None:
            out = dict(node)
            out["features"] = extra["features"]
            out["deps"] = extra["deps"]
        else:
            out = dict(base)
            out["features"] = sorted({feature: True for feature in (base.get("features") or []) + extra["features"]}.keys())
            seen = {dep.get("pkg"): True for dep in base.get("deps") or []}
            out["deps"] = (base.get("deps") or []) + [dep for dep in extra["deps"] if not seen.get(dep.get("pkg"))]
        merged[package_id] = out
    return merged

def _cargo_merge_packages(primary, secondary):
    out = []
    seen = {}
    for package in primary + secondary:
        package_id = package.get("id")
        key = package_id or package.get("name") + "@" + package.get("version")
        if key in seen:
            continue
        seen[key] = True
        out.append(package)
    return out

def _cargo_package_id_set(packages):
    ids = {}
    for package in packages:
        package_id = package.get("id")
        if package_id:
            ids[package_id] = True
    return ids

def _cargo_workspace_member_ids(metadata, packages = []):
    members = metadata.get("workspace_members")
    if members:
        return {package_id: True for package_id in members}
    return _cargo_package_id_set([
        package
        for package in packages
        if package.get("source") == None
    ])

def _cargo_dep_is_runtime(dep):
    saw_kind = False
    for kind in dep.get("dep_kinds") or []:
        saw_kind = True
        if kind.get("kind") == None:
            return True
    return not saw_kind

def _cargo_dep_is_build(dep):
    for kind in dep.get("dep_kinds") or []:
        if kind.get("kind") == "build":
            return True
    return False

def _cargo_dep_is_dev(dep):
    for kind in dep.get("dep_kinds") or []:
        if kind.get("kind") == "dev":
            return True
    return False

def _cargo_metadata_dep_refs(node, id_to_target_name, include_runtime, include_build, fail_missing = False, include_dev = False):
    deps = []
    aliases = {}
    for dep in node.get("deps") or []:
        runtime = include_runtime and _cargo_dep_is_runtime(dep)
        build = include_build and _cargo_dep_is_build(dep)
        dev = include_dev and _cargo_dep_is_dev(dep)
        if not runtime and not build and not dev:
            continue
        dep_id = dep.get("pkg")
        target_name = id_to_target_name.get(dep_id)
        if target_name == None:
            if fail_missing:
                fail("Cargo metadata dependency `" + (dep.get("name") or dep_id or "unknown") + "` of `" + (node.get("id") or "unknown") + "` has no generated target")
            continue
        deps.append("./" + target_name)
        local_name = dep.get("name")
        if local_name:
            aliases[target_name] = local_name
    return (_unique(deps), aliases)

def _cargo_metadata_deps(node, id_to_target_name, include_build, fail_missing = False, include_dev = False):
    return _cargo_metadata_dep_refs(node, id_to_target_name, True, include_build, fail_missing, include_dev)

def _cargo_metadata_build_deps(node, id_to_target_name, fail_missing = False):
    return _cargo_metadata_dep_refs(node, id_to_target_name, False, True, fail_missing)

def _cargo_version_components(version):
    build_parts = version.split("+")
    without_build = build_parts[0]
    pre_parts = without_build.split("-")
    core = pre_parts[0]
    pre = "-".join(pre_parts[1:]) if len(pre_parts) > 1 else ""
    core_parts = core.split(".")
    return {
        "major": core_parts[0] if len(core_parts) > 0 else "",
        "minor": core_parts[1] if len(core_parts) > 1 else "",
        "patch": core_parts[2] if len(core_parts) > 2 else "",
        "pre": pre,
    }

def _cargo_package_authors(package):
    return ":".join(package.get("authors") or [])

def _cargo_package_field(package, key):
    value = package.get(key)
    if value == None:
        return ""
    return value

def _cargo_rustc_env(package, target, source_root):
    crate_name = _cargo_crate_name(package, target)
    version = package["version"]
    components = _cargo_version_components(version)
    env = {
        "CARGO_CRATE_NAME": crate_name,
        "CARGO_MANIFEST_DIR": source_root,
        "CARGO_PKG_AUTHORS": _cargo_package_authors(package),
        "CARGO_PKG_DESCRIPTION": _cargo_package_field(package, "description"),
        "CARGO_PKG_HOMEPAGE": _cargo_package_field(package, "homepage"),
        "CARGO_PKG_LICENSE": _cargo_package_field(package, "license"),
        "CARGO_PKG_LICENSE_FILE": _cargo_package_field(package, "license_file"),
        "CARGO_PKG_NAME": package["name"],
        "CARGO_PKG_README": _cargo_package_field(package, "readme"),
        "CARGO_PKG_REPOSITORY": _cargo_package_field(package, "repository"),
        "CARGO_PKG_RUST_VERSION": _cargo_package_field(package, "rust_version"),
        "CARGO_PKG_VERSION": version,
        "CARGO_PKG_VERSION_MAJOR": components["major"],
        "CARGO_PKG_VERSION_MINOR": components["minor"],
        "CARGO_PKG_VERSION_PATCH": components["patch"],
        "CARGO_PKG_VERSION_PRE": components["pre"],
    }
    if "bin" in (target.get("kind") or []) or "example" in (target.get("kind") or []):
        env["CARGO_BIN_NAME"] = target.get("name") or package["name"]
    links = package.get("links")
    if links != None:
        env["CARGO_MANIFEST_LINKS"] = links
    return env

def _cargo_inventory_registry_origin(ctx, source):
    public = source in _CARGO_CRATES_IO_SOURCES
    origin = "crates.io" if public else _dependency_inventory_url(source.removeprefix("registry+")).rstrip("/")
    sources = _cargo_config_document(ctx).get("source") or {}
    names = ["crates-io"] if public else [name for name, entry in sources.items() if _dependency_inventory_url((entry.get("registry") or "").removeprefix("registry+")).rstrip("/") == origin]
    if len(names) > 1:
        return "", False
    name = names[0] if names else ""
    seen = {}
    for _ in range(len(sources) + 1):
        entry = sources.get(name) or {}
        replacement = entry.get("replace-with")
        if replacement:
            if replacement in seen or replacement not in sources:
                return "", False
            seen[replacement] = True
            name = replacement
            public = False
            continue
        kinds = [kind for kind in ["registry", "directory", "local-registry", "git"] if kind in entry]
        if not kinds:
            return ("", False) if entry or seen else (origin, public)
        if len(kinds) != 1:
            return "", False
        kind = kinds[0]
        location = entry[kind]
        if kind == "registry":
            canonical = "crates.io" if location in _CARGO_CRATES_IO_SOURCES else _dependency_inventory_url(location.removeprefix("registry+")).rstrip("/")
            return canonical, False
        if kind in ["directory", "local-registry"]:
            return kind + "+" + _cargo_manifest_path(ctx["label"]["package"], location), False
        return kind + "+" + _dependency_inventory_url(location), False
    return "", False

def _cargo_dependency_inventory(ctx, package):
    resolver = (ctx.get("label") or {}).get("id") or ""
    if not resolver:
        return {}
    record = {
        "resolver_id": content_sha256("cargo.resolver.v1\n" + resolver),
        "resolver_family": "cargo.v1",
    }
    if (ctx.get("_inventory_members") or {}).get(package.get("id")):
        return record
    source = package.get("_graph_inventory_source") or package.get("source") or ""
    if not source:
        source = "path+" + (package.get("manifest_path") or package.get("id") or "")
    revision = source.partition("#")[2] if source.startswith("git+") else ""
    if source.startswith("path+"):
        origin = "path+" + _cargo_workspace_relative_root(ctx, source.removeprefix("path+"))
    else:
        origin = _dependency_inventory_url(source)
    public = False
    if source.startswith("registry+") or source.startswith("sparse+"):
        origin, public = _cargo_inventory_registry_origin(ctx, source)
        if not ctx.get("_inventory_materialized", True):
            origin = "vendor+" + (ctx["attrs"].get("vendor_dir") or "") + "\n" + origin if origin else ""
            public = False
    record.update({
        "namespace": "cargo", "name": package["name"], "version": package["version"],
        "source_id": content_sha256("cargo.source.v1\n" + origin) if origin else "", "revision": revision,
    })
    if public and _cargo_lock_is_hex(package.get("checksum") or "", [64]):
        record.update({"osv_ecosystem": "crates.io", "osv_name": package["name"], "osv_version": package["version"]})
    return _dependency_inventory_license(record, package.get("license"), "Cargo.toml#package.license")

def _cargo_metadata_attrs(ctx, package, target, node, source_root, crate_root, aliases, host_source_root = ""):
    attrs = {
        "_dependency_inventory": _cargo_dependency_inventory(ctx, package),
        "_cargo_resolver": (ctx.get("label") or {}).get("id") or "",
        "package_name": package["name"],
        "crate_name": _cargo_crate_name(package, target),
        "version": package["version"],
        "crate_root": crate_root,
        "edition": target.get("edition") or package.get("edition") or "2021",
        "features": node.get("features") or [],
        "source": package.get("source") or "",
        "rustc_env": _cargo_rustc_env(package, target, source_root),
        "cap_lints": "allow",
    }
    if aliases:
        attrs["crate_aliases"] = aliases
    if host_source_root:
        attrs["_cargo_source_root"] = _cargo_workspace_relative_root(ctx, host_source_root)
        attrs["_cargo_materialized_source_root"] = source_root
    build_script = _cargo_build_script_target(package)
    artifacts = ((ctx.get("attrs") or {}).get("bind") or {}).get(package["name"])
    if build_script != None:
        attrs["build_script"] = source_root + "/" + _cargo_source_rel(package, build_script)
        if artifacts:
            attrs["_build_script_artifacts"] = artifacts
    elif artifacts != None:
        _cargo_bind_fail(package["name"])
    return attrs

# `bind` names Cargo packages, members or not, whose build scripts receive a
# graph artifact. Only the complete resolved package set can tell a misspelled
# name from a package outside the slice being lowered.
def _cargo_bind_validate(ctx, names):
    bind = (ctx.get("attrs") or ctx.get("attr") or {}).get("bind") or {}
    known = {name: True for name in names}
    for name in sorted(bind):
        if name not in known:
            _diagnostic_fail("cargo.bind", "bind", "No package named `" + name + "` is in the resolved Cargo graph.", "Bind a package from the resolved graph, such as: " + ", ".join(_nearest_names(name, known.keys())))

def _cargo_bind_fail(name):
    _diagnostic_fail("cargo.bind", "bind", "Package `" + name + "` has no build script, so it cannot receive a binding.", "Bind the package whose build.rs reads the variable, or remove `" + name + "` from bind.")

def _cargo_merge_aliases(left, right):
    out = {}
    for key, value in left.items():
        out[key] = value
    for key, value in right.items():
        out[key] = value
    return out

def _cargo_metadata_target_spec(ctx, package, target, node, source_root, crate_root, name, kind, deps, build_deps, aliases, rust_target, host_tool = False, host_source_root = "", source_files = {}):
    if source_files:
        original_source_root = source_root
        layout_identity = content_sha256(_json_encode(source_files))
        source_root = _cargo_materialized_source_root(ctx, name) + "-layout/" + layout_identity + "/__package"
        crate_root = source_root + "/" + _cargo_source_rel(package, target)
        if not host_source_root:
            package_path = (ctx.get("label") or {}).get("package") or ""
            host_source_root = _workspace_absolute((package_path + "/" if package_path else "") + original_source_root)
    attrs = _cargo_metadata_attrs(ctx, package, target, node, source_root, crate_root, aliases, host_source_root)
    if source_files:
        layout = _parent_dir(source_root)
        attrs["_cargo_build_script_sources"] = {layout + "/" + path: source for path, source in source_files.items()}
    attrs["_cargo_host_tool"] = host_tool
    if rust_target:
        attrs["target"] = rust_target
    checksum = package.get("checksum")
    if checksum != None:
        attrs["checksum"] = checksum
    if attrs.get("build_script") and not host_source_root:
        attrs["_build_script_inputs"] = [source_root + "/**"]
    spec = {
        "name": name,
        "kind": kind,
        "deps": deps,
        "srcs": [] if host_source_root else _cargo_package_source_globs(source_root),
        "attrs": attrs,
        "host_tool": host_tool,
    }
    if build_deps:
        spec["build_deps"] = build_deps
    return spec

def _cargo_materialized_source_root(ctx, target_name):
    package = (ctx.get("label") or {}).get("package") or ""
    target_id = package + "/" + target_name if package else target_name
    return ".struo/out/" + target_id + "/source"

def _cargo_source_fail(message):
    _diagnostic_fail("cargo.build_script_sources", "build_script_sources", message, "Map a unique locked external consumer to ../sibling/path = package@version/path source files.")

def _cargo_source_package(selector, packages):
    matches = [package for package in packages if selector in [package["name"], package["name"] + "@" + package["version"]]]
    if len(matches) != 1:
        _cargo_source_fail("Package selector `" + selector + "` must match exactly one locked package; use name@version to disambiguate")
    return matches[0]

def _cargo_source_destination_component_valid(part):
    if not part or part.endswith(".") or any([character not in "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789._-" for character in part.elems()]):
        return False
    stem = part.split(".")[0].lower()
    reserved = ["con", "prn", "aux", "nul"] + ["com" + str(index) for index in range(1, 10)] + ["lpt" + str(index) for index in range(1, 10)]
    return stem not in reserved

def _cargo_build_script_source_files(ctx, packages, workspace_member_ids, materialize_sources, vendor_dir, duplicate_counts):
    result = {}
    for selector, mappings in (ctx["attrs"].get("build_script_sources") or {}).items():
        locked = _cargo_source_package(selector, ctx.get("locked_packages", packages))
        selected = [package for package in packages if package["name"] == locked["name"] and package["version"] == locked["version"] and (package.get("source") or "") == (locked.get("source") or "")]
        if not selected:
            continue
        consumer = _cargo_source_package(selector, selected)
        if workspace_member_ids.get(consumer["id"]):
            _cargo_source_fail("Consumer `" + selector + "` must be an external package")
        if _cargo_build_script_target(consumer) == None:
            _cargo_source_fail("Consumer `" + selector + "` has no build script")
        if consumer["id"] in result:
            _cargo_source_fail("Multiple selectors name the same consumer `" + selector + "`")
        files = {}
        destinations = {}
        for destination, source in mappings.items():
            parts = destination.split("/")
            if len(parts) < 3 or parts[0] != ".." or parts[1].lower() == "__package" or not all([_cargo_source_destination_component_valid(part) for part in parts[1:]]):
                _cargo_source_fail("Destination `" + destination + "` must be ../sibling/path using ASCII letters, digits, ._- without trailing dots, reserved device names, or __package")
            normalized = "/".join(parts[1:]).lower()
            for previous, original in destinations.items():
                if normalized == previous or normalized.startswith(previous + "/") or previous.startswith(normalized + "/"):
                    _cargo_source_fail("Destination `" + destination + "` overlaps `" + original + "` after case normalization")
            destinations[normalized] = destination
            source_parts = source.split("/")
            if len(source_parts) < 2 or any([part in ["", ".", ".."] or "\\" in part or ":" in part for part in source_parts]):
                _cargo_source_fail("Source `" + source + "` must be package@version/path without traversal")
            locked_provider = _cargo_source_package(source_parts[0], ctx.get("locked_packages", packages))
            selected_providers = [package for package in packages if package["name"] == locked_provider["name"] and package["version"] == locked_provider["version"] and (package.get("source") or "") == (locked_provider.get("source") or "")]
            if not selected_providers:
                _cargo_source_fail("Source package `" + source_parts[0] + "` is not selected for this consumer's platform")
            provider = _cargo_source_package(source_parts[0], selected_providers)
            root = _cargo_package_root(provider)
            # Path packages, such as local patches, build in place rather than from the vendor directory.
            if not materialize_sources and not workspace_member_ids.get(provider["id"]) and not provider.get("_graph_host_source_root"):
                vendor_root = _cargo_vendor_source_root(ctx, vendor_dir, provider, _cargo_target_name(provider, duplicate_counts))
                package_path = (ctx.get("label") or {}).get("package") or ""
                root = _workspace_absolute((package_path + "/" if package_path else "") + vendor_root)
            files["/".join(parts[1:])] = root + "/" + "/".join(source_parts[1:])
        result[consumer["id"]] = files
    return result

def _cargo_metadata_resolution(ctx, metadata, host_metadata = None, materialize_sources = False, emit_package_ids = None):
    ctx = dict(ctx, _cargo_path_memo = {})
    target_packages = metadata.get("packages") or []
    host_packages = host_metadata.get("packages") if host_metadata != None else []
    packages = _cargo_merge_packages(target_packages, host_packages)
    workspace_member_ids = _cargo_workspace_member_ids(metadata, target_packages)
    if host_metadata != None:
        for package_id in _cargo_workspace_member_ids(host_metadata, host_packages).keys():
            workspace_member_ids[package_id] = True
    target_package_ids = _cargo_package_id_set(target_packages)
    duplicate_counts = metadata["_struo_duplicate_counts"] if "_struo_duplicate_counts" in metadata else _cargo_duplicate_counts(packages, workspace_member_ids)
    nodes = _cargo_resolve_nodes(metadata)
    host_nodes = _cargo_with_target_host_context(nodes, _cargo_resolve_nodes(host_metadata)) if host_metadata != None else nodes
    split_host = ctx["attrs"].get("split_host_variants")
    if split_host == None:
        split_host = True
    host_dependency_ids = _cargo_host_dependency_ids(packages, nodes, host_nodes, workspace_member_ids, duplicate_counts) if split_host else {}
    vendor_dir = _trim_trailing_slash(ctx["attrs"].get("vendor_dir") or "vendor")
    source_files = _cargo_build_script_source_files(ctx, packages, workspace_member_ids, materialize_sources, vendor_dir, duplicate_counts)
    rust_target = ctx["attrs"].get("target") or ""
    id_to_target_name, id_to_host_name = _cargo_dependency_name_maps(packages, duplicate_counts, host_dependency_ids, rust_target, workspace_member_ids, split_host)
    workspace_names = _cargo_workspace_library_names([
        package
        for package in packages
        if workspace_member_ids.get(package.get("id"))
    ])
    for package_id, name in workspace_names.items():
        id_to_target_name[package_id] = name
        id_to_host_name[package_id] = name
    for package in packages:
        if workspace_member_ids.get(package.get("id")) and package.get("_graph_member_host", False):
            id_to_host_name[package["id"]] = workspace_names[package["id"]] + "-host"
    targets = []
    for package in packages:
        if workspace_member_ids.get(package.get("id")):
            continue
        if emit_package_ids != None and package.get("id") not in emit_package_ids:
            continue
        target = _cargo_library_target(package)
        if target == None:
            continue
        package_id = package.get("id")
        name = id_to_target_name.get(package_id) or _cargo_target_name(package, duplicate_counts, rust_target)
        kind = _cargo_kind_for_target(target)
        host_source_root = _cargo_package_root(package) if materialize_sources else (package.get("_graph_host_source_root") or "")
        source_root = _cargo_materialized_source_root(ctx, name) if host_source_root else _cargo_vendor_source_root(ctx, vendor_dir, package, _cargo_target_name(package, duplicate_counts))
        rel_root = _cargo_source_rel(package, target)
        crate_root = source_root + "/" + rel_root
        node = nodes.get(package_id) or {}
        host_node = host_nodes.get(package_id) or node
        has_build_script = _cargo_build_script_target(package) != None

        if kind == "rust_proc_macro":
            deps, aliases = _cargo_metadata_deps(host_node, id_to_host_name, False, True)
            build_deps, build_aliases = _cargo_metadata_build_deps(host_node, id_to_host_name, True) if has_build_script else ([], {})
            targets.append(_cargo_metadata_target_spec(ctx, package, target, host_node, source_root, crate_root, name, kind, deps, build_deps, _cargo_merge_aliases(aliases, build_aliases), "", host_source_root = host_source_root, source_files = source_files.get(package_id) or {}))
            continue

        if target_package_ids.get(package_id):
            host_only = node.get("_graph_host_only", False)
            deps, aliases = _cargo_metadata_deps(node, id_to_host_name if host_only else id_to_target_name, False, True)
            build_deps, build_aliases = _cargo_metadata_build_deps(node, id_to_host_name, True) if has_build_script else ([], {})
            targets.append(_cargo_metadata_target_spec(ctx, package, target, node, source_root, crate_root, name, kind, deps, build_deps, _cargo_merge_aliases(aliases, build_aliases), "" if host_only else rust_target, host_tool = host_only, host_source_root = host_source_root, source_files = source_files.get(package_id) or {}))

        host_name = id_to_host_name.get(package_id)
        if host_name and host_name != name:
            host_materialized_source_root = _cargo_materialized_source_root(ctx, host_name) if host_source_root else source_root
            host_deps, host_aliases = _cargo_metadata_deps(host_node, id_to_host_name, False, True)
            host_build_deps, host_build_aliases = _cargo_metadata_build_deps(host_node, id_to_host_name, True) if has_build_script else ([], {})
            targets.append(_cargo_metadata_target_spec(ctx, package, target, host_node, host_materialized_source_root, host_materialized_source_root + "/" + rel_root, host_name, kind, host_deps, host_build_deps, _cargo_merge_aliases(host_aliases, host_build_aliases), "", host_tool = True, host_source_root = host_source_root, source_files = source_files.get(package_id) or {}))
    workspace = _cargo_workspace_dependency_names(metadata, id_to_target_name, id_to_host_name, ctx)
    return {
        "specs": targets,
        "workspace_deps": workspace["deps"],
        "workspace_dev_deps": workspace["dev_deps"],
        "workspace_build_deps": workspace["build_deps"],
        "workspace_dep_aliases": workspace["dep_aliases"],
        "workspace_dev_dep_aliases": workspace["dev_dep_aliases"],
        "workspace_build_dep_aliases": workspace["build_dep_aliases"],
        "workspace_package_env": workspace["package_env"],
    }

def _cargo_metadata_targets(ctx, metadata, host_metadata = None):
    return _cargo_metadata_resolution(ctx, metadata, host_metadata)["specs"]

def _cargo_vendor_source_root(ctx, vendor_dir, package, target_name):
    if package.get("_graph_source_root"):
        return package["_graph_source_root"]
    versioned = vendor_dir + "/" + target_name
    if _cargo_vendor_candidate_matches(ctx, versioned, package["version"]):
        return versioned
    bare = vendor_dir + "/" + package["name"]
    if _cargo_vendor_candidate_matches(ctx, bare, package["version"]):
        return bare
    return versioned

def _cargo_vendor_candidate_matches(ctx, candidate, version):
    package = (ctx.get("label") or {}).get("package") or ""
    relative = package + "/" + candidate if package else candidate
    manifest = _workspace_absolute(relative + "/Cargo.toml")
    return host_file_exists(manifest) and _cargo_package_version_matches(host_file_read(manifest), version)

def _cargo_package_version_matches(manifest, version):
    in_package = False
    for raw_line in manifest.split("\n"):
        line = raw_line.strip()
        if line.startswith("[") and line.endswith("]"):
            in_package = line == "[package]"
            continue
        if not in_package:
            continue
        assignment = line.split("#")[0].split("=")
        if len(assignment) < 2 or assignment[0].strip() != "version":
            continue
        value = "=".join(assignment[1:]).strip()
        return value == "\"" + version + "\"" or value == "'" + version + "'"
    return False

def _cargo_owner_relative_path(ctx, path):
    relative = _cargo_workspace_relative_path(ctx, path)
    label_package = (ctx.get("label") or {}).get("package") or ""
    if relative == None or not label_package:
        return relative
    if relative == label_package:
        return "."
    prefix = label_package + "/"
    if relative.startswith(prefix):
        return relative[len(prefix):]
    return None

# A package's inputs are its directory minus the local packages Cargo resolved
# inside it, its `target` directory, Cargo's configured target directory, and,
# at the workspace root, `.git`. Only packages from Cargo metadata count as
# nested: a fixture or example crate that no manifest refers to stays an input,
# because a crate may embed it. Only the outermost of a chain needs a pattern.
def _cargo_package_input_excludes(ctx, metadata, source_root):
    prefix = "" if source_root == "." else source_root + "/"
    roots = [prefix + "target"]
    for package in metadata.get("packages") or []:
        if package.get("source") != None:
            continue
        relative = _cargo_owner_relative_path(ctx, _cargo_workspace_package_root(package))
        if relative != None and relative != source_root and relative.startswith(prefix):
            roots.append(relative)
    target_directory = metadata.get("target_directory") or ""
    if target_directory:
        relative = _cargo_owner_relative_path(ctx, target_directory)
        if relative != None and relative.startswith(prefix):
            roots.append(relative)
    if source_root == ".":
        roots.append(".git")
    roots = sorted(_unique(roots))
    outermost = []
    for root in roots:
        if not any([root.startswith(parent + "/") for parent in outermost]):
            outermost.append(root)
    return [root + "/**" for root in outermost]

def _cargo_workspace_source_root(ctx, package):
    relative = _cargo_owner_relative_path(ctx, _cargo_workspace_package_root(package))
    if relative != None:
        return relative
    fail(ctx["label"]["id"] + ": Cargo workspace package `" + package["name"] + "` is outside the adapted project root; run Struo from a common workspace root or declare an explicit struo.star workspace")

def _cargo_workspace_name(value):
    return "cargo_" + value.replace("-", "_").replace(".", "_")

def _cargo_crate_name(package, target):
    return (target.get("name") or package["name"]).replace("-", "_")

def _cargo_workspace_library_names(packages):
    names = {}
    for package in packages:
        target = _cargo_workspace_library_target(package)
        if target != None:
            names[package["id"]] = _cargo_workspace_name(package["name"])
    return names

def _cargo_workspace_library_target(package):
    for target in package.get("targets") or []:
        kind = _cargo_workspace_target_kind(target)
        if kind == "library" or kind == "proc_macro":
            return target
    return None

def _cargo_workspace_target_name(package, target, kind, library_names):
    if kind == "library" or kind == "proc_macro":
        return library_names[package["id"]]
    prefix = _cargo_workspace_name(package["name"])
    target_name = (target.get("name") or package["name"]).replace("-", "_").replace(".", "_")
    if kind == "binary":
        return prefix + "_bin_" + target_name
    if kind == "test":
        return prefix + "_test_" + target_name
    return prefix + "_" + target_name

def _cargo_workspace_target_kind(target):
    kinds = target.get("kind") or []
    crate_types = target.get("crate_types") or []
    if "custom-build" in kinds:
        return ""
    if "proc-macro" in kinds or "proc-macro" in crate_types:
        return "proc_macro"
    # Cargo benches use the nightly-only libtest bench harness by default. A
    # benchmark crate typically opens with `#![feature(test)]`, which the
    # stable compiler rejects. `cargo test` on stable simply does not build
    # benches, so lowering them as rust_test targets makes `struo cargo -- test`
    # fail on projects that plain `cargo test` handles cleanly (ripgrep is the
    # canonical example). Skip them until Struo grows a dedicated bench
    # verb.
    if "bench" in kinds:
        return ""
    if "test" in kinds:
        return "test"
    if "lib" in kinds or any([crate_type in ["lib", "rlib", "staticlib", "cdylib", "dylib"] for crate_type in crate_types]):
        return "library"
    if "bin" in kinds or "example" in kinds:
        return "binary"
    return ""

def _cargo_workspace_crate_types(target, kind):
    if kind != "library":
        return []
    crate_types = []
    for crate_type in target.get("crate_types") or []:
        normalized = "rlib" if crate_type == "lib" else crate_type
        if normalized in ["rlib", "staticlib", "cdylib", "dylib"] and normalized not in crate_types:
            crate_types.append(normalized)
    if not crate_types:
        crate_types.append("rlib")
    if "rlib" in crate_types:
        crate_types = ["rlib"] + [crate_type for crate_type in crate_types if crate_type != "rlib"]
    return crate_types

def _cargo_workspace_target_enabled(target, node):
    enabled = {}
    for feature in node.get("features") or []:
        enabled[feature] = True
    for feature in target.get("required-features") or []:
        if not enabled.get(feature):
            return False
    return True

def _cargo_workspace_attrs(package, target, node, source_root, aliases):
    package_inputs = _cargo_package_source_globs(source_root)
    source_prefix = "" if source_root == "." else source_root + "/"
    attrs = {
        "crate_name": _cargo_crate_name(package, target),
        "crate_root": source_prefix + _cargo_source_rel(package, target),
        "edition": target.get("edition") or package.get("edition") or "2021",
        "features": node.get("features") or [],
        "rustc_env": _cargo_rustc_env(package, target, source_root),
        "cargo_package": package["name"],
        "compile_data": package_inputs,
        "_build_script_inputs": package_inputs,
    }
    if aliases:
        attrs["crate_aliases"] = aliases
    if "bin" in (target.get("kind") or []) or "example" in (target.get("kind") or []):
        attrs["_binary_output_name"] = target.get("name") or package["name"]
    build_script = _cargo_build_script_target(package)
    if build_script != None:
        attrs["build_script"] = source_prefix + _cargo_source_rel(package, build_script)
    return attrs

# Cargo resolves development dependencies for anything that exercises the
# package rather than shipping with it: tests, benchmarks, and examples. A
# library or binary built for release never sees them.
def _cargo_target_uses_dev_dependencies(target, kind):
    if kind == "test":
        return True
    return "example" in (target.get("kind") or [])

def _cargo_workspace_dep_maps(metadata, external_names, local_names):
    target_names = {}
    for package_id, name in external_names.items():
        target_names[package_id] = name
    for package_id, name in local_names.items():
        target_names[package_id] = name
    return target_names

def _cargo_workspace_target_spec(package, target, node, kind, source_root, target_names, build_target_names, local_library, rust_target = ""):
    deps, aliases = _cargo_metadata_deps(node, target_names, False, True, _cargo_target_uses_dev_dependencies(target, kind))
    build_deps, build_aliases = _cargo_metadata_build_deps(node, build_target_names, True)
    name = _cargo_workspace_target_name(
        package,
        target,
        kind,
        {package["id"]: local_library} if local_library else {},
    )
    if local_library and name != local_library and ("test" in (target.get("kind") or []) or "bench" in (target.get("kind") or []) or "bin" in (target.get("kind") or []) or "example" in (target.get("kind") or [])):
        local_ref = "./" + local_library
        if local_ref not in deps:
            deps.append(local_ref)
        library = _cargo_workspace_library_target(package)
        if library != None:
            aliases[local_library] = library.get("name") or package["name"].replace("-", "_")
    attrs = _cargo_workspace_attrs(
        package,
        target,
        node,
        source_root,
        _cargo_merge_aliases(aliases, build_aliases),
    )
    if rust_target and kind != "proc_macro":
        attrs["target"] = rust_target
    if kind == "test":
        attrs["test_cwd"] = source_root
        if _cargo_kind_for_target(target) == "rust_proc_macro":
            attrs["rustc_flags"] = _rust_builtin_extern_args("proc-macro")
    target_kind = {
        "library": "rust_library",
        "proc_macro": "rust_proc_macro",
        "binary": "rust_binary",
        "test": "rust_test",
    }[kind]
    spec = {
        "name": name,
        "kind": target_kind,
        "deps": deps,
        "srcs": _cargo_package_source_globs(source_root),
        "attrs": attrs,
    }
    if build_deps:
        spec["dependencies"] = {"build_deps": build_deps}
    return spec

def _cargo_workspace_target_specs(package, target, node, kind, source_root, target_names, build_target_names, local_library, rust_target = ""):
    crate_types = _cargo_workspace_crate_types(target, kind)
    if not crate_types:
        return [_cargo_workspace_target_spec(package, target, node, kind, source_root, target_names, build_target_names, local_library, rust_target)]
    specs = []
    for index, crate_type in enumerate(crate_types):
        spec = _cargo_workspace_target_spec(package, target, node, kind, source_root, target_names, build_target_names, local_library, rust_target)
        spec["attrs"]["crate_type"] = crate_type
        if index > 0:
            spec["name"] += "_" + crate_type.replace("-", "_")
        specs.append(spec)
    return specs

# Cargo hands an integration test or benchmark the executables of its own
# package, never the binaries of other workspace members, so the reference set
# is scoped to one package.
def _cargo_workspace_binary_refs(package, node):
    refs = []
    for target in package.get("targets") or []:
        if not _cargo_workspace_target_enabled(target, node):
            continue
        if "bin" not in (target.get("kind") or []):
            continue
        refs.append("./" + _cargo_workspace_target_name(package, target, "binary", {}))
    return refs

def _cargo_attach_bin_deps(spec, binary_refs):
    if not binary_refs:
        return
    dependencies = spec.get("dependencies") or {}
    dependencies["bin_deps"] = binary_refs
    spec["dependencies"] = dependencies

def _cargo_profile_debug_attrs(attrs, settings):
    debug = settings.get("debug", True)
    key = str(debug).lower() if type(debug) == type(True) else str(debug)
    attrs["_cargo_profile_debug"] = _CARGO_DEBUGINFO.get(key, key) != "0"
    attrs["_cargo_profile_strip_explicit"] = "strip" in settings

def _cargo_apply_package_attrs(attrs, package_attrs, profile, package, host):
    for key, value in package_attrs.items():
        attrs[key] = value
    settings = _cargo_package_profile(profile, package["name"], host, True, package.get("version") or "")
    _cargo_profile_debug_attrs(attrs, settings)
    if settings.get("lto", False) not in (False, "false", "off"):
        attrs["_cargo_local_state_supported"] = False
    flags = _cargo_profile_rustc_flags(settings)
    if flags:
        attrs["_cargo_profile_flags"] = flags

# Paths in `build_script_data` are relative to the Cargo workspace root, like
# the generated targets' own sources.
def _cargo_workspace_build_script_data(ctx, packages):
    declared = _rust_attr(ctx, "build_script_data", {})
    names = sorted([package["name"] for package in packages if _cargo_build_script_target(package) != None])
    for name in declared.keys():
        if name not in names:
            _diagnostic_fail(
                "cargo.build_script_data",
                "build_script_data",
                ctx["label"]["id"] + ": build_script_data names `" + name + "`, which is not a workspace package with a build script",
                "Use one of: " + (", ".join(names) if names else "(no workspace package has a build script)"),
            )
    return declared

# What a package's tests depend on, for `struo query affected-tests`: its Rust
# files, the directories that hold its targets (which keeps fixtures and
# snapshots beside its tests), and its manifest and Cargo configuration. Any
# other file in its tree selects a target's tests only when that target's Rust
# files mention its path, which `affected-tests` checks with
# `_affected_mentions`. A build script may read any file in its package, as may
# a target whose source sits at the package root, so those packages keep their
# whole tree. Reads no file contents, so editing a source never invalidates
# the resolved graph.
def _cargo_package_affected_srcs(package, source_root):
    if _cargo_build_script_target(package) != None:
        return None
    prefix = "" if source_root == "." else source_root + "/"
    package_root = _cargo_comparison_path(_cargo_package_root(package)) + "/"
    directories = []
    for target in package.get("targets") or []:
        source = _cargo_comparison_path(target.get("src_path") or "")
        relative = source[len(package_root):] if source.startswith(package_root) else ""
        if "/" not in relative:
            return None
        directories.append(relative.split("/")[0])
    manifests = ["Cargo.toml", "Cargo.lock", ".cargo/**", "rust-toolchain", "rust-toolchain.toml", "**/*.rs"]
    return _unique([prefix + path for path in manifests] + [prefix + directory + "/**" for directory in directories])

# Each target searches its package's Rust files for mentions, except the crate
# roots of the package's other binaries, tests, benchmarks, and examples, which
# only those targets compile, so a path one integration test names selects that
# test alone. A helper that tests share through `mod` belongs in a file that is
# no target's root, such as `tests/common/mod.rs`, where every target sees it.
# Nested `target` and `node_modules` directories hold build output and
# installed packages, never the package's own sources.
def _cargo_apply_affected_mentions(specs, source_root):
    prefix = "" if source_root == "." else source_root + "/"
    library_roots = [spec["attrs"]["crate_root"] for spec in specs if spec["kind"] in ["rust_library", "rust_proc_macro"]]
    roots = _unique([spec["attrs"]["crate_root"] for spec in specs])
    for spec in specs:
        own = spec["attrs"]["crate_root"]
        spec["attrs"]["_affected_mentions"] = [prefix + "**/*.rs"]
        others = [root for root in roots if root != own and root not in library_roots]
        spec["attrs"]["_affected_mentions_exclude"] = [prefix + "**/target/**", prefix + "**/node_modules/**"] + others

# Workspace paths outside its package that a member's build script names in
# string literals, such as shared protobuf directories. A `../` literal names
# one directly; a plain literal names one when it exists under a directory a
# `../` literal reached, as in `dir.join("../..").join("proto")`. These become
# `build_script_data`, which a sandboxed or remote run stages and which
# `affected-tests` attributes to the package. A local run also tracks what the
# script reports with `rerun-if-changed`, so a path built another way still
# reruns it there.
def _cargo_build_script_outside_paths(ctx, package, build_script, source_root):
    prefix = "" if source_root == "." else source_root + "/"
    script = _workspace_absolute(_package_relative(ctx, prefix + _cargo_source_rel(package, build_script)))
    if not host_file_exists(script):
        return []
    literals = []
    for index, literal in enumerate(host_file_read(script).split("\"")):
        for directive in ["cargo:rerun-if-changed=", "cargo::rerun-if-changed="]:
            if literal.startswith(directive):
                literal = literal[len(directive):]
        if index % 2 == 0 or not literal or len(literal) > 512:
            continue
        if any([character in literal for character in [" ", "\n", "\\", "{", "*", "?", "[", ":"]]):
            continue
        literals.append(literal)
    paths = []
    bases = []
    for literal in literals:
        if not literal.startswith("../"):
            continue
        relative = _cargo_join_relative(source_root, literal)
        if relative == None:
            continue
        if relative == "" or not _cargo_path_within(relative, source_root):
            kind = _cargo_workspace_path_kind(ctx, relative)
            if kind == "directory":
                bases.append(relative)
            if relative and kind:
                paths.append(relative + ("/**" if kind == "directory" else ""))
    for base in _unique(bases):
        for literal in literals:
            if literal.startswith("../") or literal.startswith("/") or literal.startswith("."):
                continue
            relative = _cargo_join_relative(base, literal)
            if not relative or _cargo_path_within(relative, source_root):
                continue
            if relative.split("/")[0] in ["target", ".git", ".struo"]:
                continue
            kind = _cargo_workspace_path_kind(ctx, relative)
            if kind:
                paths.append(relative + ("/**" if kind == "directory" else ""))
    return sorted(_unique(paths))

def _cargo_path_within(path, root):
    return root == "." or path == root or path.startswith(root + "/")

def _cargo_workspace_path_kind(ctx, relative):
    package = ctx["label"]["package"]
    absolute = _workspace_absolute("/".join([part for part in [package, relative] if part]) or ".")
    if host_file_exists(absolute):
        return "file"
    if host_path_exists(absolute):
        return "directory"
    return ""

# `base/relative` with `.` and `..` resolved: "" for the root itself, or None
# when it climbs above the root.
def _cargo_join_relative(base, relative):
    parts = [] if base == "." or not base else base.split("/")
    for part in relative.split("/"):
        if part == "" or part == ".":
            continue
        if part == "..":
            if not parts:
                return None
            parts.pop()
        else:
            parts.append(part)
    return "/".join(parts)

def _cargo_workspace_resolver(ctx):
    if _rust_attr(ctx, "toolchain", "") and not host_env("STRUO_BOOTSTRAP_ENVIRONMENT"):
        _diagnostic_fail("required_tool_not_found", "toolchain", "This workspace requires its declared toolchain, which only struo build, run, and test mount.", "Run struo build, run, or test on this workspace's targets locally.")
    _cargo_require_resolver_file(ctx, "manifest", "Cargo.toml")
    graph = _cargo_graph_resolver(ctx)
    if graph != None:
        return graph
    vendor_dir = _rust_attr(ctx, "vendor_dir", "")
    resolved = _cargo_resolved_metadata(ctx, vendor_dir, not vendor_dir)
    _cargo_bind_validate(ctx, [package["name"] for package in resolved["metadata"].get("packages") or []])
    emitted = _cargo_workspace_emit(ctx, resolved)
    if resolved.get("build") != None:
        emitted = dict(emitted, targets = _cargo_dev_variant_targets(_cargo_workspace_emit(ctx, resolved["build"])["targets"], emitted["targets"], resolved["dev_variants"], _cargo_example_names(resolved["metadata"].get("packages") or [])))
    return dict(emitted, targets = _cargo_split_build_scripts(emitted["targets"]))

# Maps each package that compiles differently under `cargo test` to the names
# of its library targets, so every lowering can point test dependencies at the
# `-dev` variants, including lowerings that do not emit that package.
def _cargo_dev_variant_keys(packages, variant_ids, target = "", duplicate_counts = None):
    members = {package["id"]: True for package in packages if package.get("workspace_member", False)}
    if duplicate_counts == None:
        duplicate_counts = _cargo_duplicate_counts(packages, members)
    keys = {}
    for package in packages:
        if package["id"] not in variant_ids:
            continue
        if package["id"] in members:
            library = [_cargo_workspace_name(package["name"])] if _cargo_workspace_library_target(package) != None else []
            keys[_json_encode(["member", package["name"]])] = library + [name + "-host" for name in library]
        else:
            name = _cargo_target_name(package, duplicate_counts, target)
            keys[_json_encode([package["name"], package["version"], package.get("source") or ""])] = [name, name + "-host"]
    return keys

# Examples, like tests, build only under `cargo test` and link development
# dependencies.
def _cargo_example_names(packages):
    return {_cargo_workspace_target_name(package, target, "binary", {}): True for package in packages if package.get("workspace_member", False) for target in package.get("targets") or [] if "example" in (target.get("kind") or [])}

# Libraries and binaries come from the graph `cargo build` selects. Tests and
# examples come from the graph `cargo test` selects, in which each package
# listed in `variants` compiles again as `<name>-dev` with its development
# features. Every other target is the same in both graphs.
def _cargo_dev_variant_targets(build_targets, test_targets, variants, examples):
    def owned(target):
        attrs = target["attrs"]
        if target["kind"] == "rust_test" or target["name"] in examples:
            return False
        if attrs.get("cargo_package") != None:
            return _json_encode(["member", attrs["cargo_package"]]) in variants
        return _json_encode([attrs.get("package_name"), attrs.get("version"), attrs.get("source") or ""]) in variants

    renamed = {name: name + "-dev" for names in variants.values() for name in names}
    for target in test_targets:
        if owned(target):
            renamed[target["name"]] = target["name"] + "-dev"

    def rename(ref):
        name = ref.removeprefix("./")
        return "./" + renamed[name] if ref.startswith("./") and name in renamed else ref

    targets = [target for target in build_targets if owned(target)]
    for target in test_targets:
        target = dict(target, name = renamed.get(target["name"], target["name"]), deps = [rename(ref) for ref in target.get("deps") or []])
        if target.get("dependencies"):
            target["dependencies"] = {role: [rename(ref) for ref in refs] for role, refs in target["dependencies"].items()}
        aliases = target["attrs"].get("crate_aliases")
        if aliases:
            target["attrs"] = dict(target["attrs"], crate_aliases = {renamed.get(name, name): alias for name, alias in aliases.items()})
        targets.append(target)
    return targets

def _cargo_workspace_emit(ctx, resolved):
    ctx = dict(ctx, _cargo_path_memo = {})
    metadata = resolved["metadata"]
    packages = metadata.get("packages") or []
    workspace_member_ids = _cargo_workspace_member_ids(metadata, packages)
    ctx = dict(ctx, _inventory_members = workspace_member_ids)
    workspace_packages = [
        package
        for package in packages
        if workspace_member_ids.get(package.get("id"))
    ]
    default_member_ids = {
        package_id: True
        for package_id in (metadata.get("workspace_default_members") or metadata.get("workspace_members") or workspace_member_ids.keys())
    }
    duplicate_counts = metadata["_struo_duplicate_counts"] if "_struo_duplicate_counts" in metadata else _cargo_duplicate_counts(packages, workspace_member_ids)
    nodes = _cargo_resolve_nodes(metadata)
    host_nodes = _cargo_resolve_nodes(resolved.get("host_metadata") or metadata)
    split_host = resolved["split_host"]
    host_dependency_ids = _cargo_host_dependency_ids(packages, nodes, host_nodes, workspace_member_ids, duplicate_counts) if split_host else {}
    external_names, host_external_names = _cargo_dependency_name_maps(
        packages,
        duplicate_counts,
        host_dependency_ids,
        _rust_target(ctx),
        workspace_member_ids,
        split_host,
    )
    library_names = _cargo_workspace_library_names(workspace_packages)
    target_names = _cargo_workspace_dep_maps(metadata, external_names, library_names)
    host_target_names = _cargo_workspace_dep_maps(metadata, external_names, library_names)
    for package_id, name in host_external_names.items():
        host_target_names[package_id] = name
    for package in workspace_packages:
        if package.get("_graph_member_host", False):
            host_target_names[package["id"]] = library_names[package["id"]] + "-host"
    targets = _cargo_resolver_target_specs(ctx, resolved["specs"])
    shared_attrs = _cargo_shared_attrs(ctx)
    profile = _cargo_profile(ctx)
    test_profile = _cargo_profile(ctx, "test")
    build_script_data = _cargo_workspace_build_script_data(ctx, workspace_packages)
    bind = _rust_attr(ctx, "bind", {})
    package = ctx["label"]["package"]
    cwd_prefix = "../" * len(package.split("/")) if package else ""
    cargo_root = metadata.get("workspace_root")
    relative_root = _cargo_workspace_relative_root(ctx, cargo_root) if cargo_root else ""
    workspace_inputs = [cwd_prefix + path for path in _CARGO_CONFIG_PATHS + ["rust-toolchain", "rust-toolchain.toml"]]
    member_manifests = {cwd_prefix + _cargo_workspace_relative_root(ctx, package["manifest_path"]): True for package in workspace_packages}
    workspace_inputs.extend([path for path in metadata.get("_struo_workspace_inputs") or [] if path not in member_manifests])
    resolver_patterns = _rust_attr(ctx, "resolver_inputs", []) or (ctx.get("srcs") or [])
    if package:
        for path in _CARGO_CONFIG_PATHS:
            if any([glob_matches(pattern, path) for pattern in resolver_patterns]):
                workspace_inputs.append(path)
    if relative_root and not _is_absolute_path(relative_root):
        root_prefix = cwd_prefix + (relative_root + "/" if relative_root != "." else "")
        workspace_inputs.extend([root_prefix + "Cargo.toml", root_prefix + "Cargo.lock"])
    workspace_inputs.append(cwd_prefix + struo_lock_path(ctx, _CARGO_STRUO_LOCK) + "/*.toml")
    lockfile = _rust_attr(ctx, "lockfile", "Cargo.lock")
    lockfile_key = lockfile[2:] if lockfile.startswith("./") else lockfile
    if lockfile_key != "Cargo.lock" and any([glob_matches(pattern, lockfile_key) for pattern in resolver_patterns]):
        workspace_inputs.append(lockfile_key)
    roots = []
    test_roots = []

    # Only coverage needs each test's package and the members' roots.
    measured = _rust_coverage_per_test(ctx, warn = True)
    spec_packages = {}
    member_roots = {}
    member_directories = []
    if measured:
        for package in workspace_packages:
            root = _cargo_workspace_source_root(ctx, package)
            if root not in ["", "."]:
                member_roots[package["id"]] = root
        member_directories = [path[:-len("/Cargo.toml")] for path in metadata.get("_struo_workspace_inputs") or [] if path.endswith("/Cargo.toml")]
    for package in workspace_packages:
        if resolved.get("emit_package_ids") != None and package.get("id") not in resolved["emit_package_ids"]:
            continue
        source_root = _cargo_workspace_source_root(ctx, package)
        node = nodes.get(package.get("id")) or {}
        local_library = library_names.get(package.get("id")) or ""
        package_binaries = _cargo_workspace_binary_refs(package, node)
        input_excludes = _cargo_package_input_excludes(ctx, metadata, source_root)
        package_attrs = {"_dependency_inventory": _cargo_dependency_inventory(ctx, package)}
        if input_excludes:
            package_attrs["srcs_exclude"] = input_excludes
        affected_srcs = _cargo_package_affected_srcs(package, source_root)
        if affected_srcs != None:
            package_attrs["_affected_srcs"] = affected_srcs
        build_script = _cargo_build_script_target(package)
        if build_script == None and package["name"] in bind:
            _cargo_bind_fail(package["name"])
        if build_script != None:
            artifacts = bind.get(package["name"])
            if artifacts:
                package_attrs["_build_script_artifacts"] = artifacts
            script_data = _unique((build_script_data.get(package["name"]) or []) + _cargo_build_script_outside_paths(ctx, package, build_script, source_root))
            if script_data:
                package_attrs["build_script_data"] = script_data
        first_spec = len(targets)
        for target in package.get("targets") or []:
            if not _cargo_workspace_target_enabled(target, node):
                continue
            kind = _cargo_workspace_target_kind(target)
            if not kind:
                continue
            host_only = kind != "test" and node.get("_graph_host_only", False)
            is_host = kind == "proc_macro" or host_only
            names = host_target_names if is_host else target_names
            specs = _cargo_workspace_target_specs(
                package,
                target,
                node,
                kind,
                source_root,
                names,
                host_target_names,
                local_library,
                "" if host_only else _rust_target(ctx),
            )
            for spec in specs:
                if host_only:
                    spec["attrs"]["_cargo_host_tool"] = True
                _cargo_apply_shared_attrs(spec["attrs"], shared_attrs)
                spec["attrs"]["rustc_flags"] = spec["attrs"].get("rustc_flags", []) + shared_attrs["rustflags"]["host" if is_host else "target"]
                _cargo_apply_package_attrs(spec["attrs"], package_attrs, test_profile if kind == "test" else profile, package, is_host)
                if kind == "test":
                    _cargo_attach_bin_deps(spec, package_binaries)
            targets.extend(specs)
            if kind == "test":
                test_roots.extend([spec["name"] for spec in specs])
            # `cargo build` compiles libraries and binaries, never examples.
            if kind != "test" and "example" not in (target.get("kind") or []) and default_member_ids.get(package.get("id")):
                roots.extend([spec["name"] for spec in specs])

            if kind == "library" and package.get("_graph_member_host", False):
                host_specs = _cargo_workspace_target_specs(package, target, host_nodes.get(package["id"]) or {}, kind, source_root, host_target_names, host_target_names, host_target_names[package["id"]])
                for spec in host_specs:
                    spec["attrs"]["_cargo_host_tool"] = True
                    _cargo_apply_shared_attrs(spec["attrs"], shared_attrs)
                    _cargo_apply_package_attrs(spec["attrs"], package_attrs, profile, package, True)
                targets.extend(host_specs)

            if kind != "test" and target.get("test"):
                test_spec = _cargo_workspace_target_spec(
                    package,
                    target,
                    node,
                    "test",
                    source_root,
                    names,
                    host_target_names,
                    local_library if kind != "library" else "",
                    "" if host_only else _rust_target(ctx),
                )
                test_spec["name"] = specs[0]["name"] + "_unit_tests"
                _cargo_apply_shared_attrs(test_spec["attrs"], shared_attrs)
                test_spec["attrs"]["rustc_flags"] = test_spec["attrs"].get("rustc_flags", []) + shared_attrs["rustflags"]["host" if is_host else "target"]
                _cargo_apply_package_attrs(test_spec["attrs"], package_attrs, test_profile, package, False)
                targets.append(test_spec)
                test_roots.append(test_spec["name"])

            # `cargo test` also runs the examples in a library's documentation,
            # which only an rlib or a procedural macro can link. Struo runs
            # them for host builds only.
            documented = [spec for spec in specs if spec["attrs"].get("crate_type", "rlib") == "rlib"] if kind in ["library", "proc_macro"] and target.get("doctest") and (not _rust_target(ctx) or _rust_target(ctx) == _rustc_toolchain("")[2]) else []
            if documented:
                doc_spec = _cargo_workspace_target_spec(package, target, node, "test", source_root, target_names, host_target_names, "", _rust_target(ctx))
                doc_spec["name"] = documented[0]["name"] + "_doc_tests"
                doc_spec["deps"] = _unique(doc_spec["deps"] + ["./" + documented[0]["name"]])
                doc_spec["attrs"]["doctest"] = True
                # The examples see the output of the library's build script.
                doc_spec["attrs"].pop("build_script", None)
                _cargo_apply_shared_attrs(doc_spec["attrs"], shared_attrs)
                _cargo_apply_package_attrs(doc_spec["attrs"], package_attrs, test_profile, package, False)
                targets.append(doc_spec)
                test_roots.append(doc_spec["name"])
        if affected_srcs != None:
            _cargo_apply_affected_mentions(targets[first_spec:], source_root)
        if measured:
            for spec in targets[first_spec:]:
                spec_packages[spec["name"]] = package["id"]

    for spec in targets:
        if spec["kind"] == "rust_test":
            spec["attrs"]["test_env"] = _rust_attr(ctx, "test_env", {})
            spec["attrs"]["env_inherit"] = _rust_attr(ctx, "test_env_inherit", [])
            spec["attrs"]["cacheable"] = _rust_attr(ctx, "test_cacheable", True)
            if measured and not spec["attrs"].get("doctest"):
                sources = _cargo_compiled_coverage_sources(spec_packages.get(spec["name"]), member_roots, member_directories, nodes, _rust_attr(ctx, "coverage_sources", []))
                if sources:
                    spec["attrs"]["coverage_per_test"] = True
                    spec["attrs"]["coverage_sources"] = sources
                    spec["attrs"]["_coverage_tracked_inputs"] = _unique(workspace_inputs)
                    for tool in ["llvm_cov", "llvm_profdata"]:
                        if _rust_attr(ctx, tool, ""):
                            spec["attrs"][tool] = _rust_attr(ctx, tool, "")
        elif spec["kind"] in ["rust_library", "rust_binary"] and measured:
            spec["attrs"]["coverage"] = True

    return {
        "targets": targets,
        "roots": _unique(roots),
        "attrs": {"_default_test_roots": _unique(test_roots), "_workspace_test_inputs": _unique(workspace_inputs)},
    }

def _cargo_workspace_impl(ctx):
    return {
        "label_id": ctx["label"]["id"],
        "target_kind": "cargo_workspace",
        "cargo_workspace": True,
        "targets": ctx["deps"],
    }

_RUST_COMMON_ATTRS = [
    attr("_dependency_inventory", "map<string, string>", docs = "Resolver-owned selected-package inventory and coverage evidence for capability-negotiated infrastructure reporting.", configurable = False),
    attr("crate_name", "string", docs = "Rust crate name passed to rustc. Defaults to the target name with `-` and `.` rewritten as `_`.", configurable = False),
    attr("crate_root", "string", docs = "Package-relative path to lib.rs or main.rs. Defaults to src/lib.rs for libraries and src/main.rs for binaries.", configurable = False),
    attr("edition", "string", default = "2021", docs = "Rust edition passed to rustc.", configurable = False),
    attr("features", "list<string>", default = "[]", docs = "Cargo feature names lowered to rustc `--cfg=feature=...` flags."),
    attr("crate_features", "list<string>", default = "[]", docs = "Bazel-compatible alias for `features`."),
    attr("target", "string", docs = "Rust target triple passed to `rustc --target`. Defaults to the host target.", configurable = False),
    attr("env", "map<string, string>", default = "{}", docs = "Environment variables for rustc, matching Buck2's `env` attribute.", configurable = False),
    attr("rustc_env", "map<string, string>", default = "{}", docs = "Bazel-compatible rustc environment variables.", configurable = False),
    attr("rustc_env_files", "list<string>", default = "[]", docs = "Package-relative files containing `NAME=value` entries merged into the rustc environment before `env` and `rustc_env`.", configurable = False),
    attr("rustc_flags", "list<string>", default = "[]", docs = "Additional rustc flags appended after Struo-managed flags."),
    _RUST_CODEGEN_ATTR,
    _RUST_FRONTEND_THREADS_ATTR,
    attr("coverage", "bool", default = "false", docs = "Compile this crate with LLVM source coverage and retain unused instrumented functions.", configurable = False),
    attr("cap_lints", "string", docs = "Optional rustc lint cap passed as `--cap-lints`; generated Cargo dependencies use `allow` to match Cargo dependency builds.", configurable = False),
    attr("linker", "string", docs = "Optional linker path passed as `-C linker=...`. Defaults to `cc` for host Unix binary-like targets and to the Android Native Development Kit clang wrapper for Android targets when ANDROID_NDK_HOME or android_ndk is set.", configurable = False),
    attr("linker_flags", "list<string>", default = "[]", docs = "Additional linker flags lowered to `-C link-arg=...`."),
    attr("native_linkopts", "list<string>", default = "[]", docs = "Linker flags propagated to native consumers such as Apple app or framework targets.", configurable = False),
    attr("exported_linker_flags", "list<string>", default = "[]", docs = "Buck-compatible alias for native linker flags propagated to downstream native consumers.", configurable = False),
    attr("exported_post_linker_flags", "list<string>", default = "[]", docs = "Buck-compatible propagated linker flags appended after normal exported linker flags.", configurable = False),
    attr("linker_script", "string", docs = "Package-relative linker script passed to the linker and included in the compile action inputs.", configurable = False),
    attr("android_abi", "string", docs = "Android Application Binary Interface directory (https://developer.android.com/ndk/guides/abis) for cdylib or dylib outputs, such as `arm64-v8a`; inferred from common Android target triples when omitted.", configurable = False),
    attr("android_api", "int", default = "23", docs = "Android platform level used to select the Android Native Development Kit clang wrapper for Android targets.", configurable = False),
    attr("android_ndk", "string", docs = "Android Native Development Kit root used to find clang wrapper linkers. Defaults to ANDROID_NDK_HOME.", configurable = False),
    attr("data", "list<string>", default = "[]", docs = "Package-relative runtime data file globs propagated to Rust binaries and tests.", configurable = False),
    attr("compile_data", "list<string>", default = "[]", docs = "Bazel-compatible compile-time data file globs included in the rustc action inputs.", configurable = False),
    attr("build_script_data", "list<string>", default = "[]", docs = "Package-relative globs of files outside `srcs` that the build script reads, such as shared protobuf definitions. A change to one reruns the build script and selects this target's tests. Generated Cargo targets take them from the cargo_workspace `build_script_data` attribute.", configurable = False),
    attr("build_script_jobs", "int", default = "4", docs = "Job count passed as `NUM_JOBS` to a build script that depends on `cc`, `cmake`, or `autotools`, which use it for parallel native compiles. Local Unix runs reserve one CPU slot and share idle cores through the jobserver; Windows and remote workers reserve `build_script_jobs` CPU slots. Other build scripts get one job and one slot.", configurable = False),
    attr("_affected_srcs", "list<string>", docs = "Resolver-owned globs, relative to the target's package like `srcs`, of the files that always select this target's tests in `struo query affected-tests`, which matches them instead of `srcs`. Generated Cargo targets list their package's Rust files, target directories, manifest, and Cargo configuration.", configurable = False),
    attr("_affected_mentions", "list<string>", docs = "Resolver-owned globs, relative to the target's package, of files `struo query affected-tests` searches for a changed path that `_affected_srcs` leaves out. A file that mentions the path selects this target's tests. Generated Cargo targets search their package's Rust files.", configurable = False),
    attr("_affected_mentions_exclude", "list<string>", docs = "Resolver-owned globs removed from `_affected_mentions`; a search does not enter a directory one ending in `/**` removes. Generated Cargo targets leave out nested `target` and `node_modules` directories and the crate roots only the package's other targets compile.", configurable = False),
    attr("_cargo_profile_flags", "list<string>", default = "[]", docs = "Resolver-owned rustc flags from the Cargo profile, passed before `rustc_flags` and left out of the build script's `CARGO_ENCODED_RUSTFLAGS`.", configurable = False),
    attr("_cargo_profile_debug", "bool", default = "true", docs = "Resolver-owned Cargo profile debug state, retained in dependency providers to prevent implicit stripping of requested debug information.", configurable = False),
    attr("_cargo_profile_strip_explicit", "bool", default = "true", docs = "Resolver-owned presence of an explicit Cargo strip setting. When false, a no-debug unit whose immediate dependencies also disable debug info strips standard-library debug information.", configurable = False),
    attr("_cargo_build_script_flags", "list<string>", default = "[]", docs = "Resolver-owned Cargo configuration flags for host build-script compilation. Empty with an explicit target; separate from the consuming crate's rustc_flags.", configurable = False),
    attr("_cargo_local_state_supported", "bool", default = "true", docs = "Resolver-owned eligibility for managed local execution state; false for LTO profiles even when profile flags omit LTO.", configurable = False),
    attr("srcs_exclude", "list<string>", default = "[]", docs = "Package-relative globs removed from `srcs`, `compile_data`, and build-script inputs. Changed paths that match one do not select this target's tests, and select no tests when no other target claims them. Generated Cargo targets exclude the local packages Cargo resolved inside them, their `target` directory, Cargo's configured target directory, and, at the workspace root, `.git`.", configurable = False),
    attr("crate_aliases", "map<string, string>", default = "{}", docs = "Map dependency label, package name, or crate name to the local extern crate name.", configurable = False),
    attr("aliases", "map<string, string>", default = "{}", docs = "Bazel-compatible alias map from dependency label or crate name to local extern crate name.", configurable = False),
    attr("named_deps", "map<string, string>", default = "{}", docs = "Buck-compatible alias map from local extern crate name to dependency label or crate name.", configurable = False),
    attr("cargo_package", "string", docs = "Cargo package name used to select direct external deps from a cargo_dependencies dependency set and to inherit that package's Cargo compile environment, such as CARGO_PKG_NAME, CARGO_PKG_VERSION, and CARGO_MANIFEST_DIR. Defaults to CARGO_PKG_NAME when present.", configurable = False),
    attr("build_script", "string", docs = "Package-relative Cargo build script path. Struo compiles and runs it before rustc, consumes common cargo:rustc-* stdout directives, and passes direct dependency links metadata as DEP_* env vars.", configurable = False),
    attr("build_script_tools", "list<string>", default = "[]", docs = "Host tool names the build script invokes, such as `cmake`. Each name is resolved on PATH during graph loading, a version-manager shim such as one from mise to the binary it would run; the resolved directory joins the build script's search path and the resolved path joins the action identity. Names that resolve to nothing are ignored, so a script that only needs a tool on some platforms still loads.", configurable = False),
    attr("cargo_config_env", "map<string, string>", default = "{}", docs = "Environment variables declared by Cargo configuration, applied to the compiler, the build script, the test process, and `struo run`. They sit below `env`, `rustc_env`, `test_env`, and `run_env`, matching how Cargo lets its own variables win.", configurable = False),
    attr("_binary_output_name", "string", docs = "Resolver-owned executable name before the platform extension.", configurable = False),
    attr("_cargo_source_root", "string", docs = "Resolver-owned Cargo source directory materialized through a declared host-tree action: workspace-relative inside the workspace, absolute elsewhere.", configurable = False),
    attr("_cargo_host_tool", "bool", default = "false", docs = "Resolver-owned host-tool output role used for action presentation and logical history.", configurable = False),
    attr("_cargo_resolver", "string", default = "", docs = "Resolver-owned logical label scopes action history independently of package versions and execution/cache identity.", configurable = False),
    attr("_cargo_materialized_source_root", "string", docs = "Resolver-owned Struo output directory for one materialized Cargo package.", configurable = False),
    attr("_cargo_build_script_sources", "map<string, string>", default = "{}", docs = "Resolver-owned output paths mapped to absolute host source files for a package's isolated build-script layout.", configurable = False),
    attr("_build_script_inputs", "list<string>", default = "[]", docs = "Resolver-owned source inputs made available to a generated Cargo build script.", configurable = False),
    attr("default_deps", "string", docs = "Reserved Buck-compatible default dependency mode.", configurable = False),
    attr("doc_deps", "list<string>", default = "[]", docs = "Reserved for Rust documentation-only dependencies.", configurable = False, implemented = False),
    attr("doc_env", "map<string, string>", default = "{}", docs = "Reserved for Rust documentation action environments.", configurable = False, implemented = False),
    attr("doc_link_style", "string", docs = "Reserved for Rust documentation link style selection.", configurable = False, implemented = False),
    attr("doc_linker_flags", "list<string>", default = "[]", docs = "Reserved for Rust documentation linker flags.", configurable = False, implemented = False),
    attr("doc_named_deps", "map<string, string>", default = "{}", docs = "Reserved for Rust documentation dependency aliases.", configurable = False, implemented = False),
    attr("link_deps", "list<string>", default = "[]", docs = "Reserved for Bazel-style native link dependencies.", configurable = False, implemented = False),
    attr("link_style", "string", docs = "Reserved for Buck-compatible Rust link style selection.", configurable = False, implemented = False),
    attr("mapped_srcs", "map<string, string>", default = "{}", docs = "Reserved for Buck-compatible mapped source inputs.", configurable = False, implemented = False),
    attr("proc_macro_deps", "list<string>", default = "[]", docs = "Reserved for Bazel-style procedural macro dependency separation.", configurable = False, implemented = False),
    attr("rpath", "bool", default = "false", docs = "Reserved for runtime library search path handling.", configurable = False, implemented = False),
    attr("runtime_dependency_handling", "string", docs = "Reserved for Buck-compatible runtime dependency handling.", configurable = False, implemented = False),
    attr("rustdoc_flags", "list<string>", default = "[]", docs = "Reserved for Rust documentation compiler flags.", configurable = False, implemented = False),
]

_RUST_MOBILE_ATTRS = [
    attr("crate_name", "string", docs = "Rust crate name passed to rustc. Defaults to the target name with `-` and `.` rewritten as `_`.", configurable = False),
    attr("crate_root", "string", docs = "Package-relative path to lib.rs. Defaults to src/lib.rs.", configurable = False),
    attr("edition", "string", default = "2021", docs = "Rust edition passed to rustc.", configurable = False),
    attr("features", "list<string>", default = "[]", docs = "Cargo feature names lowered to rustc `--cfg=feature=...` flags."),
    attr("crate_features", "list<string>", default = "[]", docs = "Bazel-compatible alias for `features`."),
    attr("apple_target", "string", required = True, docs = "Rust target triple passed to the Apple static library compile.", configurable = False),
    attr("android_target", "string", required = True, docs = "Rust target triple passed to the Android shared library compile.", configurable = False),
    attr("env", "map<string, string>", default = "{}", docs = "Environment variables for rustc, matching Buck2's `env` attribute.", configurable = False),
    attr("rustc_env", "map<string, string>", default = "{}", docs = "Bazel-compatible rustc environment variables.", configurable = False),
    attr("rustc_env_files", "list<string>", default = "[]", docs = "Package-relative files containing `NAME=value` entries merged into the rustc environment before `env` and `rustc_env`.", configurable = False),
    attr("rustc_flags", "list<string>", default = "[]", docs = "Additional rustc flags appended after Struo-managed flags.", configurable = False),
    attr("cap_lints", "string", docs = "Optional rustc lint cap passed as `--cap-lints`; generated Cargo dependencies use `allow` to match Cargo dependency builds.", configurable = False),
    attr("linker_flags", "list<string>", default = "[]", docs = "Additional linker flags lowered to `-C link-arg=...`.", configurable = False),
    attr("native_linkopts", "list<string>", default = "[]", docs = "Linker flags propagated to native consumers such as Apple app or framework targets.", configurable = False),
    attr("exported_linker_flags", "list<string>", default = "[]", docs = "Buck-compatible alias for native linker flags propagated to downstream native consumers.", configurable = False),
    attr("exported_post_linker_flags", "list<string>", default = "[]", docs = "Buck-compatible propagated linker flags appended after normal exported linker flags.", configurable = False),
    attr("linker_script", "string", docs = "Package-relative linker script passed to each platform linker and included in the compile action inputs.", configurable = False),
    attr("android_abi", "string", docs = "Android Application Binary Interface directory (https://developer.android.com/ndk/guides/abis) for the Android shared library output, such as `arm64-v8a`; inferred from common Android target triples when omitted.", configurable = False),
    attr("android_api", "int", default = "23", docs = "Android platform level used to select the Android Native Development Kit clang wrapper for Android targets.", configurable = False),
    attr("android_ndk", "string", docs = "Android Native Development Kit root used to find clang wrapper linkers. Defaults to ANDROID_NDK_HOME.", configurable = False),
    attr("data", "list<string>", default = "[]", docs = "Package-relative runtime data file globs propagated through each materialized platform provider.", configurable = False),
    attr("compile_data", "list<string>", default = "[]", docs = "Bazel-compatible compile-time data file globs included in each rustc action input set.", configurable = False),
    attr("build_script", "string", docs = "Package-relative Cargo build script path. Struo compiles and runs it before each platform rustc invocation and consumes common cargo:rustc-* stdout directives.", configurable = False),
    attr("build_script_tools", "list<string>", default = "[]", docs = "Host tool names the build script invokes, such as `cmake`. Each name is resolved on PATH during graph loading, a version-manager shim such as one from mise to the binary it would run; the resolved directory joins the build script's search path and the resolved path joins the action identity.", configurable = False),
]

_RUST_DEP_PROVIDERS = ["rust_crate", "rust_proc_macro", "rust_dependency_set", "c_provider"]
_RUST_NAMED_DEP_ROLES = [
    dep("proc_macro_deps", ["rust_proc_macro"], "Procedural macros compiled for the execution host and passed to rustc through --extern."),
    dep("link_deps", ["c_provider"], "Native libraries and linker options consumed by final Rust artifacts."),
]
# Every Rust target kind that accepts `build_script` can also need crates
# compiled for that script, so the role travels with the attribute rather
# than being reserved for the packages the Cargo resolver generates.
_RUST_CARGO_DEP_ROLES = [
    dep("build_deps", _RUST_DEP_PROVIDERS, "Rust crates and procedural macros compiled for a Cargo build script and passed to its rustc invocation."),
    dep("source_deps", ["cargo_source"], "Content-pinned Cargo source producers retained as compile inputs."),
    # The build still completes every definition, so a read-only command can
    # replay the whole graph, but compiling a crate never waits for packages
    # it does not depend on to be lowered.
    dep("resolution_deps", ["cargo_graph_definitions"], "Cargo definition-only completion retained for complete read-only graph replay. The target does not wait for it.", waits = False),
    dep("readiness_deps", ["cargo_compile_unit"], "Selected Cargo compile units reachable before their consumer definition settles."),
    dep("acquisition_deps", ["cargo_source_set"], "Locked Cargo sources acquired while dependency selection is still being solved."),
    dep("build_script_deps", ["rust_build_script"], "The rust_build_script target that compiles this target's `build_script`, so the script compiles without waiting for normal dependencies.", max_count = 1),
    dep("srcs", ["files"], "Targets named in `srcs`, such as a `genrule`, whose files are compiled with the crate at their source tree paths. `crate_root` may name one of them."),
] + _RUST_NAMED_DEP_ROLES

_RUST_BUILD_SCRIPT_SUFFIX = "-build-script"
_RUST_PACKAGE_ATTRS = [
    attr("package_name", "string", docs = "Original Cargo package name when the target was lowered from Cargo metadata."),
    attr("version", "string", docs = "Resolved Cargo package version when the target was lowered from Cargo metadata."),
    attr("source", "string", docs = "Cargo source identifier, such as registry+https://github.com/rust-lang/crates.io-index.", configurable = False),
    attr("checksum", "string", docs = "Cargo.lock checksum for registry packages.", configurable = False),
]
_RUST_BUILD_SCRIPT_ATTR_NAMES = {schema["name"]: True for schema in _RUST_COMMON_ATTRS + _RUST_PACKAGE_ATTRS}
_RUST_BUILD_SCRIPT_DEP_ROLES = ["build_deps", "source_deps", "acquisition_deps"]

# Cargo compiles a package's build script once its build-dependencies are
# built, and runs it once the build scripts of its dependencies that declare
# `links` have run, without waiting for the package's normal dependencies.
# Each target with a `build_script` gets a sibling rust_build_script target
# with only those edges, and takes the script's output from it. `linked` names
# the targets, without their `-dev` or `-host` suffix, whose packages declare
# `links`; it defaults to those in `targets`, and a lowering that emits part of
# a graph passes every package's.
def _cargo_split_build_scripts(targets, linked = None):
    def base(name):
        return name.removesuffix("-dev").removesuffix("-host")

    if linked == None:
        linked = {base(target["name"]): True for target in targets if (target.get("attrs") or {}).get("build_script") and ((target["attrs"].get("rustc_env") or {}).get("CARGO_MANIFEST_LINKS"))}
    split = []
    for target in targets:
        split.append(target)
        attrs = target.get("attrs") or {}
        if not attrs.get("build_script") or target["kind"] not in ["rust_library", "rust_crate", "rust_proc_macro", "rust_binary", "rust_test"]:
            continue
        name = target["name"] + _RUST_BUILD_SCRIPT_SUFFIX
        roles = target.get("dependencies") or {}
        dependencies = {role: roles[role] for role in _RUST_BUILD_SCRIPT_DEP_ROLES if roles.get(role)}
        artifacts = attrs.pop("_build_script_artifacts", {})
        if artifacts:
            dependencies["artifact_tools"] = sorted(_unique(artifacts.values()))
        links_deps = _unique([ref + _RUST_BUILD_SCRIPT_SUFFIX for ref in (target.get("deps") or []) + (roles.get("build_deps") or []) if ref.startswith("./") and base(ref[2:]) in linked])
        if links_deps:
            dependencies["links_deps"] = links_deps
        script = {
            "name": name,
            "kind": "rust_build_script",
            "srcs": target.get("srcs") or [],
            "attrs": {key: value for key, value in attrs.items() if key in _RUST_BUILD_SCRIPT_ATTR_NAMES},
        }
        if artifacts:
            script["attrs"]["_build_script_artifacts"] = artifacts
        if dependencies:
            script["dependencies"] = dependencies
        split.append(script)
        target["dependencies"] = dict(roles, build_script_deps = ["./" + name])
    return split

cargo_workspace = target_kind(
    docs = "Cargo project seed. Its graph-owned resolver reads manifests and native locks and emits first-party libraries, binaries, tests, procedural macros, build scripts, and external packages as ordinary Struo targets.",
    attrs = [
        _RUST_CODEGEN_ATTR,
        _RUST_FRONTEND_THREADS_ATTR,
        _CARGO_CODEGEN_OVERRIDES_ATTR,
        attr("toolchain", "string", docs = "system_dependency target ID, relative to the project root or, with ./, to this package, providing the Rust compiler, Cargo and linker before workspace resolution on x86_64 Linux. Every Cargo workspace built together must use the same distribution.", configurable = False),
        attr("manifest", "string", default = "Cargo.toml", docs = "Package-relative Cargo manifest path read by dependency resolution.", configurable = False),
        attr("lockfile", "string", default = "Cargo.lock", docs = "Package-relative Cargo lockfile path read as a declared resolver input.", configurable = False),
        attr("resolver_inputs", "list<string>", default = "[]", docs = "Package-relative text globs supplied to dependency resolution. Defaults to srcs when empty.", configurable = False),
        attr("metadata_refresh", "string", default = "retained-v1", docs = "Nonblank metadata observation identity. Change it to request fresh registry and Git observations without discarding build caches.", configurable = False),
        attr("metadata_file", "string", docs = "Optional explicit Cargo metadata import with struo_snapshot input, selection, and compiler host provenance.", configurable = False),
        attr("host_metadata_file", "string", docs = "Explicit Cargo metadata import bound to execution-host selection. Required with metadata_file and an explicit target.", configurable = False),
        attr("vendor_dir", "string", docs = "Optional package-relative directory containing pre-vendored crate sources. External dependencies require an explicitly bound metadata_file snapshot; omit vendor_dir to use graph-owned acquisition and selection.", configurable = False),
        attr("build_script_sources", "map<string, map<string, string>>", default = "{}", docs = "External build-script consumer package selector to sibling destination (../sibling/path) to locked source (package@version/path). Package names must resolve uniquely. Files are content-addressed inputs in a per-target layout, not Rust link dependencies.", configurable = False),
        attr("build_script_data", "map<string, list<string>>", default = "{}", docs = "Workspace package name to globs, relative to the Cargo workspace root, of files outside that package which its build script reads, such as shared protobuf definitions. Struo adds the workspace paths the build script names in string literals, so this is needed only for paths it builds another way. A declared path is staged for sandboxed and remote runs, reruns the build script when it changes, and selects the package's tests in `struo query affected-tests`.", configurable = False),
        attr("features", "list<string>", default = "[]", docs = "Cargo workspace features enabled during dependency resolution.", configurable = True),
        attr("all_features", "bool", default = "false", docs = "Enable all Cargo workspace features during dependency resolution.", configurable = True),
        attr("no_default_features", "bool", default = "false", docs = "Disable default Cargo workspace features during dependency resolution.", configurable = True),
        attr("target", "string", docs = "Rust compilation target triple used for dependency and feature selection. Defaults to the host target.", configurable = False),
        attr("dep_rustc_flags", "list<string>", default = "[]", docs = "Additional compiler flags applied to resolved external packages.", configurable = False),
        attr("build_script_jobs", "int", default = "4", docs = "Job count passed as `NUM_JOBS` to package build scripts that depend on `cc`, `cmake`, or `autotools`. Local Unix runs reserve one CPU slot and share idle cores through the jobserver; Windows and remote workers reserve `build_script_jobs` CPU slots. Lower it when remote or Windows hosts have fewer CPUs.", configurable = False),
        attr("build_script_tools", "list<string>", default = str(_CARGO_BUILD_SCRIPT_TOOLS), docs = "Host tool names that package build scripts may invoke. Each name is resolved on PATH during graph loading, a version-manager shim such as one from mise to the binary it would run, and its directory joins the build script's search path; names that resolve to nothing are ignored. Set an empty list to give build scripts nothing beyond the Rust and C toolchains.", configurable = False),
        attr("bind", "map<string, map<string, string>>", default = "{}", docs = "Binding point: package build scripts. Cargo package name, a workspace member or any registry, Git, or path package in the resolved graph, to environment variable to workspace-relative target ID, usually a system_dependency. The build scripts of packages with that name receive the target's artifact root as a declared build-host input; other packages do not. A name outside the resolved graph is an error when the workspace loads; a package without a build script is an error when it is built.", configurable = False),
        attr("test_env", "map<string, string>", default = "{}", docs = "Environment variables passed to generated test targets after inherited variables.", configurable = False),
        attr("test_env_inherit", "list<string>", default = "[]", docs = "Host environment variable names explicitly inherited by generated test targets. Disable test_cacheable when tests depend on undeclared host tools or configuration.", configurable = False),
        attr("test_cacheable", "bool", default = "true", docs = "Whether generated test targets may cache successful test results. Set false for host-dependent tests; compilation remains cacheable.", configurable = False),
        attr("coverage_per_test", "bool", default = "false", docs = "Instrument first-party libraries and binaries and collect isolated libtest coverage for generated tests with declared product sources.", configurable = False),
        attr("coverage_sources", "list<string>", default = "[]", docs = "Product Rust source paths or globs forwarded to generated tests. Keep test registration sources separate; a test's own crate root is retained as a test input.", configurable = False),
        attr("llvm_cov", "string", docs = "Compiler-matching llvm-cov; defaults to the Rust toolchain llvm-tools component.", configurable = False),
        attr("llvm_profdata", "string", docs = "Compiler-matching llvm-profdata; defaults to the Rust toolchain llvm-tools component.", configurable = False),
        attr("_default_test_roots", "list<string>", default = "[]", docs = "Resolver-owned first-party test target names used by targetless test selection.", configurable = False),
        attr("_workspace_test_inputs", "list<string>", docs = "Resolver-owned package-relative globs for inputs shared by every first-party test.", configurable = False),
    ],
    resolver = _cargo_workspace_resolver,
    lock = _CARGO_STRUO_LOCK,
    deps = [dep("deps", ["rust_crate", "rust_proc_macro", "rust_binary"], "Default first-party Cargo products emitted by native integration discovery.")],
    providers = ["cargo_workspace"],
    verbs = [verb("build", [])],
    tools = [_RUST_TOOL],
    examples = [
        example(
            "cargo-workspace-native-project",
            name = "Cargo native integration seed",
            use_when = "Use this when a Cargo project should derive first-party build and test targets from Cargo.toml.",
        ),
        example(
            "rust-binary-with-crate",
            name = "Rust binary with Cargo dependencies",
            use_when = "Resolve and compile an external registry crate through graph-owned acquisition.",
            path = "examples/cargo-workspace-with-crate",
        ),
    ],
    impl = _cargo_workspace_impl,
)

cargo = native_project(
    target_kind = "cargo_workspace",
    docs = "Recognizes a native Cargo project or workspace from Cargo.toml.",
    markers = ["Cargo.toml"],
    target_name = "cargo",
    inputs = ["Cargo.lock", "**/Cargo.toml", ".cargo/config", ".cargo/config.toml"],
    exclude = _native_project_generated_dirs(),
    # A vendored dependency's manifest is a resolver input, so `third_party`
    # and `vendor` stay in. What cannot be one is a build output tree or a
    # version control directory, and descending into either to find a handful
    # of manifests is the largest cost of loading a large workspace.
    input_exclude = ["target", ".git"],
    manifests = ["Cargo.toml", "Cargo.lock", "**/Cargo.toml", "**/.cargo-checksum.json", ".cargo/config", ".cargo/config.toml", "rust-toolchain", "rust-toolchain.toml"],
    on_match = "stop",
    requires_tools = ["rustc"],
    owned_descendant_dirs = ["tests"],
)

_CARGO_DEPENDENCY_SET_ATTRS = [
    attr("_cargo_resolved", "bool", default = "false", docs = "Resolver-owned marker indicating that Cargo packages were expanded into graph targets.", configurable = False),
    attr("_cargo_workspace_deps", "map<string, list<string>>", default = "{}", docs = "Resolver-owned target names for each workspace package's direct external dependencies.", configurable = False),
    attr("_cargo_workspace_dev_deps", "map<string, list<string>>", default = "{}", docs = "Resolver-owned target names for each workspace package's direct external dev-dependencies that are not also normal dependencies. Only test crates link them.", configurable = False),
    attr("_cargo_workspace_build_deps", "map<string, list<string>>", default = "{}", docs = "Resolver-owned execution-host target names for each workspace package's direct external build-dependencies. Only crates that declare a build_script link them into it.", configurable = False),
    attr("_cargo_workspace_dep_aliases", "map<string, map<string, string>>", default = "{}", docs = "Resolver-owned Cargo rename mappings for workspace package dependencies.", configurable = False),
    attr("_cargo_workspace_dev_dep_aliases", "map<string, map<string, string>>", default = "{}", docs = "Resolver-owned Cargo rename mappings for workspace package dev-dependencies.", configurable = False),
    attr("_cargo_workspace_build_dep_aliases", "map<string, map<string, string>>", default = "{}", docs = "Resolver-owned Cargo rename mappings for workspace package build-dependencies.", configurable = False),
    attr("_cargo_workspace_package_env", "map<string, map<string, string>>", default = "{}", docs = "Resolver-owned package-level Cargo compile environment, such as CARGO_PKG_NAME, CARGO_PKG_VERSION, and a workspace-relative CARGO_MANIFEST_DIR, for each workspace package. Crates that set cargo_package inherit it below their own rustc_env.", configurable = False),
]

# Both sets only regroup their packages' providers. Passing early outputs through
# lets a crate start at the metadata of the packages, instead of after the
# slowest one in the workspace finishes generating code.
cargo_dependencies = target_kind(
    accepts_ready_dependencies = True,
    docs = "Cargo dependency graph consumed by Rust targets. Local path dependencies resolve in Starlark; external packages resolve through graph actions, from the pins `struo lock` writes when there are any. Native Cargo selection is never invoked.",
    attrs = [
        _RUST_CODEGEN_ATTR,
        _RUST_FRONTEND_THREADS_ATTR,
        _CARGO_CODEGEN_OVERRIDES_ATTR,
        attr("manifest", "string", default = "Cargo.toml", docs = "Package-relative Cargo manifest path read by dependency resolution.", configurable = False),
        attr("lockfile", "string", default = "Cargo.lock", docs = "Package-relative Cargo lockfile path read as a declared resolver input.", configurable = False),
        attr("resolver_inputs", "list<string>", default = "[]", docs = "Package-relative text globs supplied to the resolver. Defaults to srcs when empty or omitted; set this when build sources include binary or large files.", configurable = False),
        attr("metadata_file", "string", docs = "Optional checked-in JavaScript Object Notation output from cargo metadata with struo_snapshot input, selection, and compiler host provenance.", configurable = False),
        attr("host_metadata_file", "string", docs = "Checked-in Cargo metadata snapshot with host selection provenance for the execution host. Required when metadata_file is combined with an explicit target.", configurable = False),
        attr("vendor_dir", "string", docs = "Package-relative directory containing vendored crate sources, third_party/rust/vendor when only metadata_file is set. External dependencies then require metadata_file; omit both so Struo resolves and downloads them.", configurable = False),
        attr("build_script_sources", "map<string, map<string, string>>", default = "{}", docs = "External build-script consumer package selector to sibling destination (../sibling/path) to locked source (package@version/path). Package names must resolve uniquely. Files are content-addressed inputs in a per-target layout, not Rust link dependencies.", configurable = False),
        attr("packages", "list<string>", default = "[]", docs = "Optional package names to expose from this dependency set. Defaults to all resolved external packages.", configurable = True),
        attr("features", "list<string>", default = "[]", docs = "Cargo workspace features enabled during dependency resolution or bound by the metadata import.", configurable = True),
        attr("all_features", "bool", default = "false", docs = "Enable all Cargo workspace features; imported metadata must bind the same selection.", configurable = True),
        attr("no_default_features", "bool", default = "false", docs = "Disable default Cargo workspace features; imported metadata must bind the same selection.", configurable = True),
        attr("target", "string", docs = "Rust compilation target triple used for dependency and feature selection. Defaults to the host target.", configurable = False),
        attr("dep_rustc_flags", "list<string>", default = "[]", docs = "Additional rustc flags applied to each resolved crate build. Proc-macro and host-tool crates do not take the panic strategy, optimization level, codegen units or link-time optimization from them, so they keep the compiler's unwind strategy and compile quickly.", configurable = False),
        attr("build_script_jobs", "int", default = "4", docs = "Job count passed as `NUM_JOBS` to package build scripts that depend on `cc`, `cmake`, or `autotools`. Local Unix runs reserve one CPU slot and share idle cores through the jobserver; Windows and remote workers reserve `build_script_jobs` CPU slots. Lower it when remote or Windows hosts have fewer CPUs.", configurable = False),
        attr("build_script_tools", "list<string>", default = str(_CARGO_BUILD_SCRIPT_TOOLS), docs = "Host tool names that package build scripts may invoke. Each name is resolved on PATH during graph loading, a version-manager shim such as one from mise to the binary it would run, and its directory joins the build script's search path; names that resolve to nothing are ignored. Set an empty list to give build scripts nothing beyond the Rust and C toolchains.", configurable = False),
    ] + _CARGO_DEPENDENCY_SET_ATTRS,
    resolver = _cargo_dependencies_resolver,
    lock = _CARGO_STRUO_LOCK,
    deps = [dep("deps", ["rust_crate", "rust_proc_macro", "rust_dependency_set"], "Resolver-generated locked packages aggregated into the Rust dependency set.")],
    providers = ["rust_dependency_set"],
    verbs = [verb("build", [])],
    tools = [_RUST_TOOL],
    examples = [
        example(
            "cargo-path-dependencies",
            name = "Cargo local path dependency set",
            use_when = "Expose local path dependencies to an authored Rust target.",
        ),
        example(
            "cargo-dependencies-with-crate",
            name = "Registry crates for declared Rust targets",
            use_when = "Declare Rust targets yourself and take their crates from Cargo.toml.",
        ),
    ],
    impl = _cargo_dependencies_impl,
)

cargo_dependency_set = target_kind(
    accepts_ready_dependencies = True,
    docs = "External packages a `cargo_dependencies` target resolved to: all of them, or those of one workspace package. Its resolver emits these, and consumers depend on the `cargo_dependencies` target instead.",
    attrs = _CARGO_DEPENDENCY_SET_ATTRS + [
        attr("_affected_deps", "list<string>", default = "[]", docs = "Resolver-owned name of the `cargo_dependencies` target. Its changed inputs select the tests that use this set.", configurable = False),
    ],
    deps = [dep("deps", ["rust_crate", "rust_proc_macro"], "The selected external packages.")],
    providers = ["rust_dependency_set"],
    verbs = [verb("build", [])],
    examples = [
        example(
            "cargo-dependencies-with-crate",
            name = "Registry crates for declared Rust targets",
            use_when = "Declare Rust targets yourself and take their crates from Cargo.toml.",
            entrypoint = "cargo_dependencies",
        ),
    ],
    impl = _cargo_dependencies_impl,
)

rust_library = target_kind(
    accepts_ready_dependencies = True,
    docs = "Rust library compiled with rustc. Rlibs feed Rust deps, staticlibs feed Apple linkers, and Android cdylibs are packaged as native shared libraries.",
    attrs = _RUST_COMMON_ATTRS + [
        attr("crate_type", "string", default = "rlib", docs = "Rust crate type for the library output. Defaults to `rlib`; final artifacts may use `staticlib`, `cdylib`, or `dylib`.", configurable = False),
        attr("llvm_ir_mode", "string", default = "", allowed_values = ["", "thin_lto", "partitioned"], enables_provider = "llvm_ir_provider", docs = "Optional LLVM IR orchestration mode: `thin_lto` emits raw Rust bitcode, optionally partitions it into content-stable shards, and pre-links ThinLTO bitcode for `llvm_binary`; `partitioned` compiles shards directly to native objects.", configurable = False),
        attr("llvm_ir_partitions", "int", default = "1", docs = "Number of deterministic LLVM IR shards when `llvm_ir_mode` is set. Values <= 1 optimize the crate as one unit.", configurable = False),
        attr("llvm_opt_level", "string", default = "3", allowed_values = ["0", "1", "2", "3", "s", "z"], docs = "LLVM optimization level used when `llvm_ir_mode` is enabled. Defaults to `3`."),
        attr("llvm_bin_dir", "string", docs = "Optional directory containing matching `clang` and `llvm-ar` executables for `llvm_ir_mode`.", configurable = False),
        attr("clang", "string", docs = "Path to `clang` when `llvm_ir_mode` is enabled.", configurable = False),
        attr("archiver", "string", docs = "Path to `llvm-ar` or `ar` when `llvm_ir_mode` is enabled.", configurable = False),
        attr("python", "string", docs = "Path to `python3` used by the LLVM IR partitioner when `llvm_ir_partitions > 1`.", configurable = False),
    ],
    deps = [dep("deps", _RUST_DEP_PROVIDERS, "Rust crate dependencies consumed through --extern and C providers linked into final artifacts.")] + _RUST_CARGO_DEP_ROLES,
    providers = ["rust_crate", "llvm_ir_provider", "native_linkable", "apple_linkable", "android_native_library"],
    verbs = [verb("build", ["library"])],
    tools = [_RUST_TOOL],
    examples = [
        example(
            "rust-library-minimal",
            name = "Minimal Rust library",
            use_when = "Start here for a first-party Rust rlib target with no external dependencies.",
        ),
    ],
    impl = _rust_library_impl,
)

rust_mobile_library = target_kind(
    docs = "Rust library materialized by Apple and Android consumers as native mobile libraries.",
    attrs = _RUST_MOBILE_ATTRS,
    deps = [dep("deps", ["rust_mobile_crate"], "Rust mobile crate dependencies materialized recursively for the consuming Apple or Android platform.")],
    providers = ["rust_mobile_crate", "native_linkable", "apple_linkable", "android_native_library"],
    verbs = [verb("build", [])],
    tools = [_RUST_TOOL],
    examples = [
        example(
            "rust-native-mobile-library",
            name = "Rust native mobile library",
            use_when = "Use this when Rust shared code should be one target that Apple and Android consumers materialize as native libraries.",
        ),
        example(
            "native-mobile-shared-code-e2e",
            name = "Shared mobile code app graph",
            use_when = "Use this when one Rust codebase should be packaged into Android and linked into Apple apps alongside Swift and Kotlin shared code.",
        ),
    ],
    impl = _rust_mobile_library_impl,
)

rust_binary = target_kind(
    accepts_ready_dependencies = True,
    docs = "Rust executable compiled with rustc from a main crate and Rust crate deps.",
    attrs = _RUST_COMMON_ATTRS + [
        attr("msvc_pdb", "bool", default = "false", docs = "Declare the default .pdb beside the executable when the MSVC linker produces it.", configurable = False),
        attr("args", "list<string>", default = "[]", docs = "Arguments passed to the executable during `struo run`, before any arguments supplied on the command line.", configurable = False),
        attr("run_env", "map<string, string>", default = "{}", docs = "Environment variables passed to the executable during `struo run`.", configurable = False),
        attr("env_inherit", "list<string>", default = "[]", docs = "Host environment variable names inherited during `struo run` before `run_env` overrides.", configurable = False),
    ],
    deps = [dep("deps", _RUST_DEP_PROVIDERS, "Rust crate dependencies consumed through --extern and C providers linked into the executable.")] + _RUST_CARGO_DEP_ROLES,
    providers = ["rust_binary", "struo_executable"],
    verbs = [
        verb("build", ["binary"]),
        verb("run", ["default"], ["binary"]),
    ],
    tools = [_RUST_TOOL],
    examples = [
        example(
            "rust-binary-minimal",
            name = "Minimal Rust executable",
            use_when = "Start here for a runnable first-party Rust executable with no external dependencies.",
        ),
        example(
            "rust-binary-with-crate",
            name = "Rust binary with Cargo dependencies",
            use_when = "Use this when a binary consumes external crates resolved from Cargo.toml and Cargo.lock.",
            path = "examples/cargo-workspace-with-crate",
            entrypoint = "cargo_workspace",
        ),
    ],
    impl = _rust_binary_impl,
)

rust_test = target_kind(
    docs = "Rust test crate using libtest or a compatible custom harness, run through the generic Struo test verb.",
    attrs = _RUST_COMMON_ATTRS + [
        attr("coverage_per_test", "bool", default = "false", docs = "Measure each exact libtest case with LLVM coverage and process-tree validation. Currently requires Linux strace.", configurable = False),
        attr("coverage_sources", "list<string>", default = "[]", docs = "Product Rust source globs expected in the instrumented binary. Instrument dependency crates with coverage = true.", configurable = False),
        attr("_coverage_tracked_inputs", "list<string>", default = "[]", docs = "Resolver-owned package-relative workspace files, such as the lockfile and toolchain pins, whose change can affect any test.", configurable = False),
        attr("llvm_cov", "string", docs = "llvm-cov executable matching the compiler, defaults to the compiler llvm-tools component.", configurable = False),
        attr("llvm_profdata", "string", docs = "llvm-profdata executable matching the compiler, defaults to the compiler llvm-tools component.", configurable = False),
        attr("args", "list<string>", default = "[]", docs = "Arguments passed to the compiled libtest binary when running the test verb.", configurable = False),
        attr("test_env", "map<string, string>", default = "{}", docs = "Environment variables passed to the test runner.", configurable = False),
        attr("test_cwd", "string", docs = "Package-relative working directory for the test process. Targets derived from Cargo metadata set it to the package root, matching where Cargo runs a test binary; leave it unset to run from the workspace root.", configurable = False),
        attr("env_inherit", "list<string>", default = "[]", docs = "Host environment variable names inherited by the test runner before `test_env` overrides.", configurable = False),
        attr("crate", "target", docs = "A `rust_library` whose crate this test compiles with `--test`: its sources, crate root, crate name, edition, features, rustc flags, environment and dependencies, plus this target's own `srcs`, `deps` and flags, like Bazel's rules_rust `crate`. Unit tests in the library's sources run. Cannot be combined with `crate_root`.", configurable = False),
        attr("use_libtest_harness", "bool", default = "true", docs = "Use rustc --test, or compile the crate's own main with cfg(test). A custom harness must support libtest-compatible listing, filtering and result output.", configurable = False),
        attr("doctest", "bool", default = "false", docs = "Run the documentation examples of the library in `crate_root` with `rustdoc --test`, linked against the library and the other `deps`, instead of compiling a test binary. Doctests run on the host target as one unit, without selecting individual examples. Generated Cargo targets add one for each library Cargo would doctest.", configurable = False),
        attr("report_time", "bool", default = "true", docs = "Whether to record per-test durations. The runner asks libtest for `-Z unstable-options --report-time` and sets `RUSTC_BOOTSTRAP=1` for the test process when the environment does not already set it, which test processes and anything they spawn inherit. Binaries that reject the flags run without them and report no durations. Set it to `false` for tests whose behavior depends on `RUSTC_BOOTSTRAP`.", configurable = False),
        attr("labels", "list<string>", default = "[]", docs = "Labels exposed through struo_test_info for test discovery.", configurable = True),
        attr("size", "string", default = "medium", allowed_values = ["small", "medium", "large", "enormous"], docs = "Additional tag for test_suite filters. Does not change timeout_ms.", configurable = False),
        attr("timeout_ms", "int", docs = "Optional test timeout in milliseconds.", configurable = False),
        attr("cacheable", "bool", default = "true", docs = "Whether successful test results may be restored from the action cache. Disable this for tests whose outcome depends on host tools or configuration that are not declared inputs, such as tests that inherit `PATH` or `HOME` through `env_inherit`. Compilation stays cacheable.", configurable = False),
    ],
    deps = [
        dep("deps", _RUST_DEP_PROVIDERS, "Rust crate dependencies consumed through --extern and C providers linked into the test executable."),
        dep("bin_deps", ["rust_binary"], "Executables the test spawns. Each one is exposed to the compiler and to the test process as `CARGO_BIN_EXE_<binary name>` holding its absolute path, matching what Cargo gives an integration test."),
        dep("crate", ["rust_crate"], "The `rust_library` named in `crate`, whose crate this test compiles as a test harness. The test also depends on the library's dependencies, in every role this kind declares.", max_count = 1, attribute = True, inherits = True),
    ] + _RUST_CARGO_DEP_ROLES,
    providers = ["rust_test", "struo_test_info"],
    verbs = [
        verb("build", ["binary"]),
        verb("test", ["default", "test_results", "logs"]),
        verb("test-discovery", ["test_inventory"]),
    ],
    tools = [_RUST_TOOL],
    examples = [
        example(
            "rust-test-minimal",
            name = "Minimal Rust test",
            use_when = "Use this when a Rust crate should run unit or integration tests through Struo's generic test verb.",
        ),
        example(
            "rust-test-crate-minimal",
            name = "Unit tests of a Rust library through `crate`",
            use_when = "Use this when the `#[cfg(test)]` unit tests inside a rust_library should run without repeating its sources and dependencies on the test.",
        ),
    ],
    impl = _rust_test_impl,
)

rust_crate = target_kind(
    accepts_ready_dependencies = True,
    docs = "Resolved third-party Rust crate lowered from Cargo package metadata into a normal Struo Rust library target.",
    attrs = _RUST_COMMON_ATTRS + [
        attr("package_name", "string", required = True, docs = "Original Cargo package name."),
        attr("version", "string", required = True, docs = "Resolved Cargo package version."),
        attr("source", "string", docs = "Cargo source identifier, such as registry+https://github.com/rust-lang/crates.io-index.", configurable = False),
        attr("checksum", "string", docs = "Cargo.lock checksum for registry packages.", configurable = False),
    ],
    deps = [dep("deps", _RUST_DEP_PROVIDERS, "Resolved Cargo package dependencies and C providers linked into final artifacts.")] + _RUST_CARGO_DEP_ROLES,
    providers = ["rust_crate"],
    verbs = [verb("build", ["rlib"])],
    tools = [_RUST_TOOL],
    examples = [
        example(
            "rust-crate-minimal",
            name = "Rust crate minimal",
            use_when = "Use this when inspecting the lowered target shape for one resolved Cargo package.",
        ),
    ],
    impl = _rust_crate_impl,
)

rust_build_script = target_kind(
    accepts_ready_dependencies = True,
    docs = "Cargo build script compiled from its build-dependencies and run once the build scripts it takes links metadata from have run. The Rust target that names it in `build_script_deps` compiles with its output.",
    attrs = _RUST_COMMON_ATTRS + _RUST_PACKAGE_ATTRS + [
        attr("_build_script_artifacts", "map<string, string>", docs = "Resolver-owned environment bindings for artifact tool inputs.", configurable = False),
    ],
    deps = [role for role in _RUST_CARGO_DEP_ROLES if role["name"] in _RUST_BUILD_SCRIPT_DEP_ROLES] + [
        dep("artifact_tools", ["artifact"], "Build-host package roots exposed to this build script."),
        dep("links_deps", ["rust_build_script"], "Build scripts of dependencies that declare `links`. Each runs first, and its metadata reaches this script as DEP_* variables."),
    ],
    providers = ["rust_build_script"],
    verbs = [verb("build", ["build_script"])],
    tools = [_RUST_TOOL],
    examples = [
        example(
            "rust-build-script-minimal",
            name = "Rust library with a separately compiled build script",
            use_when = "Use this when a crate's build script should compile in parallel with the crate's normal dependencies.",
        ),
    ],
    impl = _rust_build_script_impl,
)

rust_proc_macro = target_kind(
    docs = "Rust procedural macro compiled for the execution host and consumed through --extern by Rust targets.",
    attrs = _RUST_COMMON_ATTRS + [
        attr("package_name", "string", docs = "Original Cargo package name when the target was lowered from Cargo metadata."),
        attr("version", "string", docs = "Resolved Cargo package version when the target was lowered from Cargo metadata."),
        attr("source", "string", docs = "Cargo source identifier, such as registry+https://github.com/rust-lang/crates.io-index.", configurable = False),
        attr("checksum", "string", docs = "Cargo.lock checksum for registry packages.", configurable = False),
    ],
    deps = [dep("deps", _RUST_DEP_PROVIDERS, "Rust crate dependencies consumed by the procedural macro and C providers linked into the host plugin.")] + _RUST_CARGO_DEP_ROLES,
    providers = ["rust_proc_macro"],
    verbs = [verb("build", ["proc_macro"])],
    tools = [_RUST_TOOL],
    examples = [
        example(
            "rust-proc-macro-minimal",
            name = "Minimal Rust procedural macro",
            use_when = "Use when a Rust crate exports a procedural macro consumed by other Rust targets.",
        ),
    ],
    impl = _rust_proc_macro_impl,
)
