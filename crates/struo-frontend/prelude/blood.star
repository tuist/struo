# Release archives by version. Blood is a pre-alpha whose releases change the
# language and the compiler's output, so a new one is added here only after the
# intermediate code it writes has been checked against this file.
_BLOOD_RELEASES = {
    "0.0.22": {
        "linux-arm64": "2a40114ff137097ea3910351f8859762712af567d5d4387ccf92ed15071da468",
        "linux-x86_64": "f2189452575967f00d754e8a9c67dc6a915f9d8e8110b65514dcf52547e20b7b",
        "macos-arm64": "c25990eff1787df0a1be04a66173f5f46c32d0c9c90766ec3b28a70d6f17d5c4",
    },
}
_BLOOD_TARGETS = {
    "linux-arm64": "aarch64-unknown-linux-gnu",
    "linux-x86_64": "x86_64-unknown-linux-gnu",
    "macos-arm64": "aarch64-apple-darwin",
}
_BLOOD_IR_SCHEMA = "b2.seed.ir.v1"
_BLOOD_MINIMUM_CLANG = 16
_BLOOD_TEST_FILES = ["**/*_tests.blood", "**/*_test.blood", "**/*_spec.blood", "**/tests.blood", "**/tests/**"]
_BLOOD_HIDDEN_FILES = [".*", ".*/**", "**/.*", "**/.*/**"]

def _blood_platform(os, arch):
    arch = {"aarch64": "arm64", "amd64": "x86_64"}.get(arch, arch)
    return {"darwin": "macos"}.get(os, os) + "-" + arch

def _blood_execution_platform(ctx):
    machine = execution_platform()
    if machine == None:
        _diagnostic_fail("blood.unknown_platform", None, "Struo does not know which platform the selected provider runs commands on, so it cannot choose a Blood compiler for " + ctx["label"]["id"], "Declare it in struo.star: use_infrastructure(execution = {..., \"properties\": {\"platform\": {\"OSFamily\": \"linux\", \"Arch\": \"x86_64\"}}}).")
    return _blood_platform(machine["os"], machine["arch"])

def _blood_target_platform(ctx):
    configuration = ctx.get("configuration") or {}
    platform = _blood_platform(configuration.get("os") or host_os(), configuration.get("arch") or host_arch())
    if platform not in _BLOOD_TARGETS:
        _diagnostic_fail("blood.unsupported_platform", None, ctx["label"]["id"] + ": Struo cannot build Blood programs for " + platform, "Build for one of " + ", ".join(sorted(_BLOOD_TARGETS)) + ", such as `--config os=linux --config arch=x86_64`.")
    return platform

def _blood_toolchain_impl(ctx):
    version = ctx["attr"]["version"]
    if not version:
        _diagnostic_fail("blood.version_required", "version", "This project does not say which Blood release it uses, and releases are not compatible with each other.", "Add `toolchain: \"" + sorted(_BLOOD_RELEASES)[-1] + "\"` to `workspace.blood`, or to `package.blood` when there is no workspace.")
    checksums = ctx["attr"].get("checksums") or _BLOOD_RELEASES.get(version)
    if not checksums:
        _diagnostic_fail("blood.unknown_version", "version", "Struo has no checksums for Blood " + version + ".", ["Use Blood " + ", ".join(sorted(_BLOOD_RELEASES)), "Set `checksums` on the `blood_workspace` target to try this release"])
    platform = _blood_execution_platform(ctx)
    if platform not in checksums:
        _diagnostic_fail("blood.no_compiler", "checksums", "Struo has no Blood " + version + " compiler for " + platform + ".", "Build on one of " + ", ".join(sorted(checksums)) + ".")
    root = declare_output("root")
    download(
        urls = ["https://github.com/anomalyco/blood/releases/download/v" + version + "/blood-" + version + "-" + platform + ".tar.gz"],
        integrity = {"sha256": checksums[platform]},
        extract = "tar.gz",
        executables = ["blood"],
        destination = root,
        display_name = "Fetch Blood " + version,
        presentation = _action_metadata(package = _action_package("github", "anomalyco/blood", version = version, digest = "sha256:" + checksums[platform]), platforms = [_action_platform("struo", platform, usage = "execution")]),
    )
    return {"label_id": ctx["label"]["id"], "blood_toolchain": True, "blood_root": root, "blood_version": version, "default_output": root}

def _blood_dep(ctx, field):
    for dep in ctx["deps"]:
        if dep.get(field):
            return dep
    return None

def _blood_root(ctx):
    toolchain = _blood_dep(ctx, "blood_toolchain")
    if toolchain == None:
        _diagnostic_fail("blood.toolchain_required", "deps", ctx["label"]["id"] + " has no Blood compiler.", "Let Struo generate this target from `workspace.blood` or `package.blood`.")
    return toolchain["blood_root"]

# A path for a command that runs in `directory`. Remote workers have no fixed
# root that Struo could name, so theirs go up from the directory.
def _blood_from(directory, path):
    return "../" * len(directory.split("/")) + path if _blood_worker() else execution_path(path)

# Every command gets a store and a home of its own, because two compilers that
# share a store refuse each other's work. They start empty unless the project
# turned on local execution state.
def _blood_env(ctx, stage, state = None):
    env = {
        "HOME": _blood_from(stage["directory"], (state["path"] if state else ctx["scratch_dir"]) + "/home"),
        "TMPDIR": _blood_from(stage["directory"], ctx["scratch_dir"] + "/tmp"),
        "BLOOD_DAEMON": "0",
        "BLOOD_TOOLCHAIN": "local",
        "PATH": "/nonexistent",
    }
    if stage["packages"]:
        env["BLOOD_PKG_CACHE"] = _blood_from(stage["directory"], stage["packages"])
        env["BLOOD_OFFLINE"] = "1"
    return env

def _blood_run(ctx, step, argv, stage, inputs, outputs, display_name, memory_mib = 1536, **options):
    scratch = ctx["scratch_dir"]
    run_action(
        display_name = display_name,
        history = _action_history(ctx, "blood", step, options.pop("variants", [])),
        argv = argv,
        cwd = stage["directory"],
        inputs = _unique(stage["files"] + inputs),
        outputs = outputs,
        clean_paths = [scratch, stage["directory"] + "/.blood"] + options.pop("clean_paths", []),
        create_dirs = [scratch + "/home", scratch + "/tmp"],
        depends_on_prior_actions = False,
        resources = {"cpu_slots": 4, "memory_bytes": memory_mib * 1024 * 1024},
        identifier = ctx["label"]["id"] + ":" + step,
        **options
    )

def _blood_compiler(ctx, root, stage, state = None):
    return [_blood_from(stage["directory"], root + "/blood"), "--db", _blood_from(stage["directory"], (state["path"] if state else ctx["scratch_dir"]) + "/store")]

# The kept store of one step, or None when every run starts from an empty one.
# What the compiler finds in the store can change the bytes it writes, and Struo
# keeps results that were made this way on this computer. It also refuses remote
# execution while the setting is on.
def _blood_state(ctx, step, identity, growth_mib):
    if not local_execution_state_enabled():
        return None
    return local_execution_state(
        namespace = "blood.store.v1",
        key = [ctx["label"]["id"], step],
        compatibility = [_blood_dep(ctx, "blood_toolchain")["blood_version"], host_os(), host_arch()] + identity,
        estimated_growth_bytes = growth_mib * 1024 * 1024,
        portable = True,
    )

def _blood_package_prefix(ctx):
    return ctx["label"]["package"] + "/" if ctx["label"]["package"] else ""

def _blood_glob(member, patterns):
    prefix = member["dir"] + "/" if member["dir"] else ""
    return [_glob_literal(prefix) + pattern for pattern in patterns]

# The files of one package that a command may read. Running tests can read
# fixtures, and a package with C code has headers and libraries, so those get
# every file. Only `blood check` and `blood test` read the package's own tests.
# Blood refuses links in a package. The copy would turn them into plain files.
def _blood_member_files(member, step):
    exclude = _blood_glob(member, _BLOOD_HIDDEN_FILES) + [_glob_literal(path) + "/**" for path in member["nested"]]
    if step == "program" and not member["batches"]:
        exclude.extend(_blood_glob(member, _BLOOD_TEST_FILES))
    everything = step == "test" or member["link"]
    return glob(_blood_glob(member, ["**/*"] if everything else ["**/*.blood"]), exclude = exclude, symlinks = "reject")

# Lays out a workspace that holds only the packages this target needs, so other
# packages cannot affect the result. The compiler walks directories, so the name
# of the layout depends on its list of files: a deleted source file cannot stay
# behind from an earlier build.
#
# A kept store remembers the directory it last read and keeps reading that one,
# so with `state` the directory keeps its name and is emptied first.
def _blood_stage(ctx, step, state = None):
    prefix = _blood_package_prefix(ctx)
    files = []
    for member in json_decode(ctx["attr"]["_members"]):
        files.extend(_blood_member_files(member, step if member["name"] == ctx["attr"]["package"] else "program"))
    if step == "test":
        files.extend(_file_globs(ctx["attr"].get("data") or []))
    external = ctx["attr"].get("_external") or []
    if external:
        files.append(prefix + "package.lock")
    files = sorted(_unique(files))
    workspace = ctx["attr"].get("_workspace") or ""
    if workspace:
        files = [path for path in files if path != prefix + "workspace.blood"]
    directory = ctx["build_dir"] + "/workspace-" + content_sha256("\n".join(files))[:16]
    if state:
        directory = ctx["build_dir"] + "/workspace"
        prepare_path(directory, kind = "remove")
    staged = [directory + "/" + path[len(prefix):] for path in files]
    copy_path(files, directory, kind = "files", strip_prefix = prefix[:-1], identifier = ctx["label"]["id"] + ":stage", display_name = "Lay out Blood packages · " + ctx["label"]["name"])
    if workspace:
        write_path(directory + "/workspace.blood", workspace)
        staged.append(directory + "/workspace.blood")
    dependencies = _blood_dep(ctx, "blood_packages") if external else None
    packages = dependencies["blood_packages"] if dependencies else ""
    return {"directory": directory, "files": staged + ([packages] if packages else []), "packages": packages, "sources": files}

def _blood_dependencies_impl(ctx):
    prefix = _blood_package_prefix(ctx)
    files = sorted(glob(ctx["srcs"]))
    directory = ctx["build_dir"] + "/workspace-" + content_sha256("\n".join(files))[:16]
    copy_path(files, directory, kind = "files", strip_prefix = prefix[:-1], identifier = ctx["label"]["id"] + ":stage", display_name = "Lay out Blood manifests")
    fetched = ctx["build_dir"] + "/fetched"
    packages = declare_output("packages")
    root = _blood_root(ctx)
    stage = {"directory": directory, "files": [directory + "/" + path[len(prefix):] for path in files], "packages": ""}
    git = "git" if _blood_worker() else host_which("git")
    env = _blood_env(ctx, stage)
    env.update({"BLOOD_PKG_CACHE": _blood_from(directory, fetched), "PATH": _blood_tool_path([git])})
    _blood_run(
        ctx,
        "packages.fetch",
        [_blood_from(directory, root + "/blood"), "pkg", "fetch"],
        stage,
        [root],
        [fetched],
        "Fetch Blood packages",
        env = env,
        clean_paths = [fetched],
        toolchain_identity = "struo.blood.fetch.v1",
        source_files = _action_source_files(files),
    )
    # The compiler checks every package against `package.lock` again when it
    # reads it. Its Git mirrors are only useful for fetching, and their pack
    # files differ between computers.
    copy_path(fetched, packages, kind = "tree", exclude_names = ["*.git"], display_name = "Keep Blood packages")
    return {"label_id": ctx["label"]["id"], "blood_packages": packages, "default_output": packages}

def _blood_worker():
    execution = execution_context()
    if not execution or (execution.get("executor") or execution.get("provider")) == "local":
        return None
    return execution

def _blood_tool_path(tools):
    return ":".join(_unique([_parent_dir(tool) for tool in tools if "/" in tool] + ["/usr/bin", "/bin", "/usr/sbin", "/sbin"]))

def _blood_clang(ctx, platform):
    execution = _blood_worker()
    if execution:
        toolchain = (execution.get("properties") or {}).get("blood")
        clang = toolchain.get("clang") if type(toolchain) == "dict" and toolchain.get("schema_version") == 1 else None
        if type(clang) != "string" or not clang.startswith("/") or ".." in clang.split("/"):
            _diagnostic_fail("blood.worker_clang", None, "Struo does not know where Clang is on the workers that build " + ctx["label"]["id"] + ".", "Add `\"blood\": {\"schema_version\": 1, \"clang\": \"/usr/bin/clang\"}` to the `properties` of `use_infrastructure(execution = ...)`, with the path in the worker's image.")
        return {"path": clang, "identity": "struo.blood.clang.worker.v1\x00" + content_sha256(_json_encode(execution))}
    requested = ctx["attr"].get("clang") or ""
    clang = _resolve_host_executable(requested) if requested else ""
    for name in [] if requested else ["clang"] + ["clang-" + str(version) for version in range(24, _BLOOD_MINIMUM_CLANG - 1, -1)]:
        clang = _version_manager_tool(name, host_which_optional(name))
        if clang:
            break
    if not clang:
        _diagnostic_fail("blood.clang", "clang", "Blood programs need Clang " + str(_BLOOD_MINIMUM_CLANG) + " or newer, and none is installed.", "Install Clang, or set `clang` on the `blood_workspace` target.")
    version = host_command([clang, "--version"]).strip()
    number = version.partition("clang version ")[2].partition(".")[0]
    if not number.isdigit() or int(number) < _BLOOD_MINIMUM_CLANG:
        _diagnostic_fail("blood.clang", "clang", "`" + clang + "` is not Clang " + str(_BLOOD_MINIMUM_CLANG) + " or newer: " + version.split("\n")[0], "Install a newer Clang, or set `clang` on the `blood_workspace` target.")
    target = "--target=" + _BLOOD_TARGETS[platform]
    linker = host_command([clang, target, "-print-prog-name=ld"]).strip()
    libc = _struo_host_libc()
    if platform != _blood_execution_platform(ctx):
        startup = "" if platform.startswith("macos") else host_command([clang, target, "-print-file-name=crt1.o"]).strip()
        if not startup.startswith("/"):
            _diagnostic_fail("blood.cross_link", None, ctx["label"]["id"] + ": " + clang + " has no " + ("Apple SDK" if platform.startswith("macos") else "C library") + " to link a program for " + platform + " with.", "Build it on " + platform + (", or install that platform's C library and linker, such as `gcc-aarch64-linux-gnu` or `gcc-x86-64-linux-gnu` on Debian and Ubuntu." if not platform.startswith("macos") else "."))
        libc = host_file_sha256(startup) + host_file_sha256(host_command([clang, target, "-print-file-name=libc.so.6"]).strip())
    return {
        "path": clang,
        "identity": "\x00".join(["struo.blood.clang.v1", host_os(), host_arch(), clang, host_file_sha256(clang), version]),
        "link_identity": "\x00".join([libc, linker, host_file_sha256(linker) if linker.startswith("/") else ""]),
    }

def _blood_check_impl(ctx):
    provider = {"label_id": ctx["label"]["id"], "target_kind": "blood_package", "blood_package": ctx["attr"]["package"]}
    if ctx["verb"] != "build":
        return provider
    root = _blood_root(ctx)
    state = _blood_state(ctx, "check", [], 128)
    stage = _blood_stage(ctx, "check", state)
    log = declare_output("check.txt")
    _blood_run(
        ctx,
        "package.check",
        _blood_compiler(ctx, root, stage, state) + ["check", ctx["attr"]["dir"] or "."],
        stage,
        [root],
        [log],
        "Check Blood package · " + ctx["attr"]["package"],
        env = _blood_env(ctx, stage, state),
        local_state = state,
        stdout = log,
        toolchain_identity = "struo.blood.check.v1",
        source_files = _action_source_files(stage["sources"]),
    )
    provider["default_output"] = log
    return provider

# Where Blood 0.0.22 looks for the LLVM library that it compiles with when no
# Clang is chosen, newest first.
def _blood_llvm(platform):
    if platform == "macos-arm64":
        paths = ["/opt/homebrew/opt/llvm@23/lib/libLLVM.23.1.dylib", "/opt/homebrew/opt/llvm/lib/libLLVM.23.1.dylib", "/opt/homebrew/opt/llvm/lib/libLLVM.dylib"]
    else:
        paths = []
        for version in range(23, 17, -1):
            name = "libLLVM.so." + str(version) + ".1"
            paths.extend(["/usr/lib/" + _BLOOD_TARGETS[platform].partition("-")[0] + "-linux-gnu/" + name, "/usr/lib/llvm-" + str(version) + "/lib/" + name])
    for path in paths:
        if host_file_exists(path):
            return path
    return ""

# Builds the program in one step with the compiler's own store, which makes an
# edit as fast as in `blood build`. The steps of the other way start over in the
# compiler every time, but their results can be shared.
def _blood_build_with_store(ctx, platform, clang, binary, presentation):
    # Blood compiles in its own process with this library, which is faster than
    # starting Clang for every file.
    llvm = _blood_llvm(platform)
    identity = [clang["identity"], clang.get("link_identity", ""), llvm, host_file_sha256(llvm) if llvm else ""]
    state = _blood_state(ctx, "program", identity, 256)
    root = _blood_root(ctx)
    stage = _blood_stage(ctx, "program", state)
    _blood_link_arguments({"stage": stage["directory"], "members": json_decode(ctx["attr"]["_members"]), "external": [], "os": platform.partition("-")[0]}, "")
    env = _blood_env(ctx, stage, state)
    env.update({"BLOOD_CC": clang["path"], "PATH": _blood_tool_path([clang["path"]])})
    if llvm:
        env.update({"BLOOD_LIBLLVM": llvm, "BLOOD_RELEASE_CC": "libllvm"})
    _blood_run(
        ctx,
        "program.build",
        _blood_compiler(ctx, root, stage, state) + ["build", ctx["attr"]["entry"], "-o", _blood_from(stage["directory"], binary), "--target", _BLOOD_TARGETS[platform]],
        stage,
        [root],
        [binary],
        "Build Blood program · " + (ctx["attr"].get("output_name") or ctx["attr"]["package"]),
        env = env,
        local_state = state,
        clean_paths = [binary],
        toolchain_identity = "\x00".join(["struo.blood.build.v1"] + identity),
        source_files = _action_source_files(stage["sources"]),
        presentation = presentation,
        variants = [platform],
    )

def _blood_binary_impl(ctx):
    platform = _blood_target_platform(ctx)
    name = ctx["attr"].get("output_name") or ctx["attr"]["package"]
    binary = declare_output("bin/" + name)
    os, _, arch = platform.partition("-")
    provider = {"label_id": ctx["label"]["id"], "target_kind": "blood_binary", "binary": binary, "default_output": binary}
    provider.update(_struo_executable_fields(binary, os = _struo_normalize_os(os), architecture = _struo_normalize_architecture(arch), linkage = "dynamic"))
    if ctx["verb"] == "run":
        _blood_run_program(ctx, platform, binary)
        return provider
    if ctx["verb"] != "build":
        return provider
    clang = _blood_clang(ctx, platform)
    root = _blood_root(ctx)
    presentation = _action_metadata(platforms = [_action_platform("blood", _BLOOD_TARGETS[platform])])
    if local_execution_state_enabled() and platform == _blood_execution_platform(ctx):
        _blood_build_with_store(ctx, platform, clang, binary, presentation)
        return provider
    stage = _blood_stage(ctx, "program")
    ir = ctx["build_dir"] + "/ir"
    _blood_run(
        ctx,
        "program.emit",
        _blood_compiler(ctx, root, stage) + ["build", "--emit", "ir", ctx["attr"]["entry"], "-o", _blood_from(stage["directory"], ir), "--target", _BLOOD_TARGETS[platform]],
        stage,
        [root],
        [ir],
        "Compile Blood to LLVM IR · " + name,
        env = _blood_env(ctx, stage),
        clean_paths = [ir],
        toolchain_identity = "struo.blood.emit.v1",
        source_files = _action_source_files(stage["sources"]),
        presentation = presentation,
        variants = [platform],
    )
    expand_actions(
        implementation = "blood_link_plan",
        inputs = [ir + "/MANIFEST.txt"] + ([stage["packages"], stage["directory"] + "/package.lock"] if stage["packages"] else []),
        outputs = [binary],
        args = {
            "name": name,
            "ir": ir,
            "target": _BLOOD_TARGETS[platform],
            "os": os,
            "clang": clang,
            "members": json_decode(ctx["attr"]["_members"]),
            "external": ctx["attr"].get("_external") or [],
            "stage": stage["directory"],
            "packages": stage["packages"],
        },
        presentation = presentation,
    )
    return provider

def _blood_run_program(ctx, platform, binary):
    if platform != _blood_execution_platform(ctx):
        _diagnostic_fail("blood.foreign_program", None, ctx["label"]["id"] + " is built for " + platform + ", which cannot run on " + _blood_execution_platform(ctx) + ".", "Leave out `--config os=...` and `--config arch=...`, or use `struo build`.")
    run_dir = ctx["build_dir"] + "/run"
    log = run_dir + "/stdout.log"
    prepare_path(run_dir, kind = "directory", identifier = ctx["label"]["id"] + ":run-prepare")
    run_action(
        display_name = "Run Blood program · " + ctx["label"]["name"],
        source_files = _action_source_files([binary]),
        argv = [binary] + ((ctx.get("run") or {}).get("args") or []),
        inputs = [binary],
        outputs = [run_dir, log],
        stdout = log,
        stderr = log,
        env = {"HOME": execution_path(run_dir + "/home"), "PATH": _blood_tool_path([])},
        cacheable = False,
        toolchain_identity = "struo.blood.run.v1",
        identifier = ctx["label"]["id"] + ":run",
    )
    write_path(run_dir + "/run.json", _run_result_json(ctx["label"]["id"]))

def _blood_plan_fail(message):
    _diagnostic_fail("blood.ir_manifest", None, message, "Use a Blood release that Struo supports: " + ", ".join(sorted(_BLOOD_RELEASES)) + ".")

def _blood_ir_manifest(text, target):
    fields = {}
    shards = []
    sources = []
    native_flags = []
    for line in text.split("\n"):
        key, separator, value = line.partition(": ")
        if key == "native-cflags":
            native_flags = value.split(" ")
        elif key == "native-src":
            sources.append({"path": value.split(" ")[0], "flags": native_flags})
        elif separator:
            fields[key] = value
        elif line:
            path, _, rest = line.partition(" ")
            size = rest.partition(" ")[0]
            if not path.endswith(".ll") or "/" in path or not size.isdigit():
                _blood_plan_fail("Struo does not understand `" + line + "` in the compiler's list of LLVM IR files.")
            shards.append((path, int(size)))
    if fields.get("schema") != _BLOOD_IR_SCHEMA or not shards or not fields.get("cflags"):
        _blood_plan_fail("The compiler wrote LLVM IR in the format `" + fields.get("schema", "") + "`, and Struo reads `" + _BLOOD_IR_SCHEMA + "`.")
    if fields.get("target") != target:
        _blood_plan_fail("The compiler wrote LLVM IR for `" + fields.get("target", "") + "` instead of `" + target + "`.")
    return {"shards": shards, "sources": sources, "flags": fields["cflags"].split(" ")}

# Fetched packages are named in the lock only, so which of them this program
# links is known once their manifests are there.
def _blood_external_members(args, root):
    if not args["external"]:
        return []
    lock_path = args["stage"] + "/package.lock"
    lock = _blood_manifest_parse("package.lock", host_file_read(root + lock_path), "Lock")
    locked = {item["name"]: item["hash"].removeprefix("blake3:") for item in lock.get("deps", [])}
    pending = list(args["external"])
    members = {}
    for index in range(len(locked) * len(locked) + len(pending) + 1):
        if index >= len(pending):
            break
        name = pending[index]
        if name in members:
            continue
        if name not in locked:
            _diagnostic_fail("blood.lock", None, "`package.lock` does not pin `" + name + "`.", "Run `blood pkg lock` and commit `package.lock`.")
        directory = args["packages"] + "/" + locked[name]
        path = directory + "/package.blood"
        members[name] = _blood_package(path, host_file_read(root + path))
        members[name]["root"] = directory
        pending.extend([dependency["name"] for dependency in members[name]["deps"]])
    return members.values()

def _blood_link_arguments(args, root):
    inputs = []
    directories = []
    libraries = []
    frameworks = []
    flags = []
    members = [dict(member, root = _blood_path(args["stage"], member["dir"])) for member in args["members"]]
    for member in members + _blood_external_members(args, root):
        for section in ["common", args["os"]]:
            spec = member["link"].get(section) or {}
            for path in spec.get("lib_dirs", []):
                inputs.append(_blood_path(member["root"], path))
                directories.append("-L" + inputs[-1])
            libraries.extend(["-l" + name for name in spec.get("libs", [])])
            for name in spec.get("frameworks", []):
                frameworks.append(name)
            for flag in spec.get("ld_flags", []):
                path = flag.removeprefix("-L").removeprefix("-Wl,-rpath,")
                if flag.startswith("-L") and not path.startswith("/"):
                    inputs.append(_blood_path(member["root"], path))
                    flag = "-L" + inputs[-1]
                elif flag.startswith("-Wl,-rpath,") and path[0] not in "/@":
                    _diagnostic_fail("blood.relative_rpath", None, "Package `" + member["name"] + "` sets the library search path `" + path + "`, which only works in the checkout that built the program.", "Use a system directory, or `@executable_path` on macOS.")
                flags.append(flag)
    framework_arguments = []
    for name in _unique(frameworks):
        framework_arguments.extend(["-framework", name])
    return (_unique(directories) + _unique(libraries) + framework_arguments + flags, _unique(inputs))

_BLOOD_LINK_FLAGS = {
    # `nopack-relative-relocs` keeps the program working on every C library
    # Blood supports, whichever computer linked it.
    "linux": ["-Wl,--gc-sections", "-Wl,--build-id=none", "-Wl,-z,relro,-z,now", "-Wl,--push-state", "-Wl,--as-needed", "-lm", "-ldl", "-lpthread", "-Wl,--pop-state", "-Wl,-z,nopack-relative-relocs", "-Wl,-s"],
    "macos": ["-Wl,-dead_strip", "-Wl,-x", "-lm"],
}

def blood_link_plan(ctx):
    args = ctx["args"]
    root = workspace_root() + "/"
    label = ctx["label"]["id"]
    manifest = _blood_ir_manifest(host_file_read(root + ctx["inputs"][0]), args["target"])
    clang = args["clang"]
    env = {"PATH": _blood_tool_path([clang["path"]])}
    objects = []
    compiles = []
    for path, size in manifest["shards"]:
        # Files are numbered in order, so one more file renames all later ones.
        # A name without the number keeps their results.
        name = path.partition("-")[2].removesuffix(".ll")
        shard = ctx["build_dir"] + "/shards/" + name + ".ll"
        output = ctx["build_dir"] + "/objects/" + name + ".o"
        if output in objects:
            _blood_plan_fail("The compiler wrote two LLVM IR files called `" + name + "`.")
        copy_path(args["ir"] + "/" + path, shard, identifier = label + ":shard:" + name)
        objects.append(output)
        compiles.append((-size, name, shard, output))
    # Struo starts these in groups and waits for each group, so files of about
    # the same size go together.
    for _, name, shard, output in sorted(compiles):
        run_action(
            display_name = "Compile " + name + " · " + args["name"],
            argv = [clang["path"], "-c"] + manifest["flags"] + [shard, "-o", output],
            inputs = [shard],
            outputs = [output],
            env = env,
            depends_on_prior_actions = False,
            intermediate = True,
            resources = {"memory_bytes": 256 * 1024 * 1024},
            toolchain_identity = clang["identity"],
            identifier = label + ":compile:" + name,
        )
    for index in range(len(manifest["sources"])):
        source = manifest["sources"][index]
        output = ctx["build_dir"] + "/objects/native-" + str(index) + ".o"
        run_action(
            display_name = "Compile " + source["path"].partition("/")[2].partition("/")[2] + " · " + args["name"],
            argv = [clang["path"], "-c"] + source["flags"] + [source["path"], "-o", _blood_from(args["ir"], output)],
            cwd = args["ir"],
            inputs = [args["ir"] + "/native"],
            outputs = [output],
            env = env,
            depends_on_prior_actions = False,
            intermediate = True,
            toolchain_identity = clang["identity"] + "\x00" + clang.get("link_identity", ""),
            identifier = label + ":compile-native:" + str(index),
        )
        objects.append(output)
    binary = ctx["outputs"][0]
    libraries, library_inputs = _blood_link_arguments(args, root)
    target = [flag for flag in manifest["flags"] if flag.startswith("--target=")]
    run_action(
        display_name = "Link " + args["name"],
        argv = [clang["path"]] + target + [cmd_args(objects, use_arg_file = {"path": ctx["build_dir"] + "/link.rsp"})] + _BLOOD_LINK_FLAGS[args["os"]] + libraries + ["-o", binary],
        inputs = objects + library_inputs,
        outputs = [binary],
        env = env,
        depends_on_prior_actions = False,
        resources = {"memory_bytes": 512 * 1024 * 1024},
        toolchain_identity = clang["identity"] + "\x00" + clang.get("link_identity", ""),
        identifier = label + ":link",
    )

# Turns `blood --json test` into a test report. Splitting the text at its quotes
# separates strings from punctuation, and strings are copied without decoding
# them. A failure is also printed, because the compiler's report is one line of
# JSON.
_BLOOD_TEST_REPORT = '''
function text(raw) {
    gsub(/\\\\n/, "\\n", raw)
    gsub(/\\\\t/, "\\t", raw)
    gsub(/\\\\"/, "\\"", raw)
    gsub(/\\\\\\\\/, "\\\\", raw)
    return raw
}
function value(raw) {
    if (key[1] == "ok" && depth == 1) ok = raw
    if (key[1] == "refusals" && depth == 3) refused[key[3]] = raw
    if (key[1] != "choices") return
    if (depth == 3) choice[key[3]] = raw
    if (depth == 4 && key[3] == "observation") choice["observed " key[4]] = raw
}
function finish(    passed, detail) {
    if (depth != 3) return
    if (key[1] == "refusals") {
        if (refused["why"] != "no matching tests" || filtered) {
            broken = 1
            printf "%s: %s\\n", text(refused["name"]), text(refused["why"]) > "/dev/stderr"
        } else empty = 1
        delete refused
    }
    if (key[1] == "choices") {
        passed = choice["observed stop"] == "Complete" && choice["refusal"] == ""
        detail = choice["refusal"] != "" ? choice["refusal"] : choice["observed detail"]
        if (detail == "") detail = choice["observed stop"]
        if (seen[choice["name"]]++) repeated = 1
        if (!passed) {
            failed++
            if (choice["refusal"] == "") printf "%s: %s\\n", text(choice["name"]), text(detail) > "/dev/stderr"
        }
        cases = cases (total++ ? "," : "") "{\\"id\\":\\"" target "::" choice["name"] "\\",\\"name\\":\\"" choice["name"] "\\",\\"suite\\":\\"" target "\\",\\"status\\":\\"" (passed ? "passed" : "failed") "\\",\\"attempts\\":[{\\"status\\":\\"" (passed ? "passed\\"" : "failed\\",\\"failure\\":{\\"message\\":\\"" detail "\\"}") "}],\\"runner_metadata\\":{}}"
        delete choice
    }
}
BEGIN { RS = "\\"" }
quoted {
    slashes = 0
    for (i = length($0); i > 0 && substr($0, i, 1) == "\\\\"; i--) slashes++
    string = string $0
    if (slashes % 2) { string = string "\\""; next }
    quoted = 0
    pending = 1
    next
}
{
    for (i = 1; i <= length($0); i++) {
        c = substr($0, i, 1)
        if (c == ":") { key[depth] = string; pending = 0 }
        else if (c == "{" || c == "[") key[++depth] = ""
        else if (c == "," || c == "}" || c == "]") {
            if (pending) value(string)
            else if (literal != "") value(literal)
            pending = 0
            literal = ""
            if (c == "}") finish()
            if (c != ",") depth--
        } else if (c !~ /[ \\n\\r\\t]/) literal = literal c
    }
    quoted = 1
    string = ""
}
END {
    good = !broken && !failed && (ok == "true" || (empty && !total))
    printf "{\\"schema\\":\\"struo.test_results.v1\\",\\"target\\":\\"%s\\",\\"runner\\":{\\"type\\":\\"blood\\",\\"metadata\\":{}},\\"status\\":\\"%s\\",\\"summary\\":{\\"total\\":%d,\\"passed\\":%d,\\"failed\\":%d,\\"skipped\\":0,\\"flaky\\":0},%s\\"cases\\":[", target, good ? "passed" : "failed", total, total - failed, failed, repeated ? "\\"selection_supported\\":false," : "" > results
    printf "%s", cases > results
    printf "],\\"artifacts\\":{\\"logs\\":[\\"%s\\"],\\"native_results\\":[\\"%s\\"]}}\\n", log_path, native_path > results
    exit !good
}
'''

# The compiler exits with 2 for a package without tests, which is not a failure,
# so the report decides whether the tests passed. Temporary files go outside the
# project: a test that looks for a repository or a `.gitignore` in the parents of
# its files would find the project's.
_BLOOD_TEST_SCRIPT = """awk=$1 reporter=$2 target=$3 results=$4 log=$5 native=$6 filtered=$7
shift 7
temporary=$(mktemp -d) || exit 1
trap 'rm -rf "$temporary"' EXIT
mkdir "$temporary/home" "$temporary/tmp" || exit 1
export HOME="${HOME:-$temporary/home}" TMPDIR="${TMPDIR:-$temporary/tmp}"
"$@" > "$native" 2> "$log"
status=$?
cat "$log" >&2
LC_ALL=C "$awk" -v target="$target" -v results="$results" -v log_path="$STRUO_LOG" -v native_path="$STRUO_NATIVE" -v filtered="$filtered" -f "$reporter" "$native" 2>> "$log"
passed=$?
if [ "$passed" -ne 0 ]; then
    cat "$log" >&2
    exit 1
fi
[ "$status" -eq 0 ] || [ "$status" -eq 2 ]
"""

def _blood_test_impl(ctx):
    directory = _test_output_dir(ctx)
    results = directory + "/test_results.json"
    log = directory + "/blood.log"
    native = directory + "/native_results.json"
    filters = (ctx.get("test") or {}).get("filters") or []
    provider = {
        "label_id": ctx["label"]["id"],
        "target_kind": "blood_test",
        "test_info": {
            "schema": "struo.test_info.v1",
            "target": ctx["label"]["id"],
            "runner": {"type": "blood", "display_name": "Blood tests", "metadata": {}},
            "command": {"argv": ["blood", "test", ctx["attr"]["dir"] or "."], "env": ctx["attr"].get("env") or {}, "cwd": "."},
            "outputs": {"results": results, "logs": [log], "native_results": [native], "coverage": []},
            "listing": {"supported": True, "strategy": "normalized_results"},
            "filtering": {"case_filtering": "runner_args"},
            "sharding": {"supported": False},
            "retries": {"supported": False, "default_attempts": 1},
            "execution": {"cacheable": True, "timeout_ms": ctx["attr"].get("timeout_ms"), "run_from_workspace_root": True},
            "labels": ctx["attr"].get("labels") or [],
            "metadata": {},
        },
    }
    if ctx["verb"] != "test":
        return provider
    platform = _blood_target_platform(ctx)
    if platform != _blood_execution_platform(ctx):
        _diagnostic_fail("blood.foreign_program", None, ctx["label"]["id"] + " tests a program for " + platform + ", which cannot run on " + _blood_execution_platform(ctx) + ".", "Leave out `--config os=...` and `--config arch=...`, or run the tests on that platform.")
    clang = _blood_clang(ctx, platform)
    root = _blood_root(ctx)
    stage = _blood_stage(ctx, "test")
    reporter = ctx["build_dir"] + "/report.awk"
    write_path(reporter, _BLOOD_TEST_REPORT)
    worker = _blood_worker()
    env = _blood_env(ctx, stage)
    env.pop("HOME")
    env.pop("TMPDIR")
    env.update({
        "BLOOD_CC": clang["path"],
        "PATH": _blood_tool_path([clang["path"]]),
        "STRUO_LOG": log,
        "STRUO_NATIVE": native,
    })
    env.update(ctx["attr"].get("env") or {})
    selected = []
    for name in filters:
        selected.extend(["-k", name.removeprefix(ctx["label"]["id"] + "::")])
    _blood_run(
        ctx,
        "package.test",
        ["sh" if worker else host_which("sh"), "-c", _BLOOD_TEST_SCRIPT, "blood-test", "awk" if worker else host_which("awk"), _blood_from(stage["directory"], reporter), ctx["label"]["id"], _blood_from(stage["directory"], results), _blood_from(stage["directory"], log), _blood_from(stage["directory"], native), "1" if filters else ""] +
        _blood_compiler(ctx, root, stage) + ["--json", "test", ctx["attr"]["dir"] or "."] + (["--exact"] + selected if selected else []),
        stage,
        [root, reporter],
        [results, log, native],
        "Test Blood package · " + ctx["attr"]["package"],
        # Struo splits its memory between the tests it runs at the same time and
        # refuses one that asks for more than its share. A larger estimate would
        # stop all tests on a computer with 1 GB for each core.
        memory_mib = 512,
        env = env,
        clean_paths = [results, log, native],
        toolchain_identity = "struo.blood.test.v1\x00" + clang["identity"] + "\x00" + clang.get("link_identity", ""),
        source_files = _action_source_files(stage["sources"]),
        **({"timeout_ms": ctx["attr"]["timeout_ms"]} if ctx["attr"].get("timeout_ms") else {})
    )
    return provider

# With `tests`, the compiler wants the `test_deps` of every package it sees, also
# of those whose tests it leaves alone.
def _blood_closure(start, members, by_name, tests):
    pending = [start]
    order = []
    external = []
    for index in range(len(members) * len(members) * 2 + 1):
        if index >= len(pending):
            break
        directory = pending[index]
        if directory in order:
            continue
        order.append(directory)
        member = members[directory]
        path = _blood_join(directory, "package.blood")
        for dependency in member["deps"] + (member["test_deps"] if tests else []):
            if dependency["source"] in ["Blood", "Git"]:
                external.append(dependency["name"])
                continue
            found = _blood_path(directory, dependency["path"]) if dependency["source"] == "Path" else by_name.get(dependency["name"])
            if found == None or found not in members:
                names = _nearest_names(dependency["name"], [name for name in by_name], 3)
                _diagnostic_fail("blood.dependency", "deps", "`" + path + "` depends on `" + dependency["name"] + "`, which is not a member of this workspace.", ["Add it to `members` in `workspace.blood`, or give it a `source`"] + (["Members with a similar name: " + ", ".join(names)] if names else []))
            pending.append(found)
    return (sorted(order), _unique(external))

def _blood_workspace_resolver(ctx):
    files = ctx["files"]
    manifests = sorted([path for path in files if path == "package.blood" or path.endswith("/package.blood")])
    dirs = [_parent_dir(path) for path in manifests]
    workspace = _blood_manifest_parse("workspace.blood", files["workspace.blood"], "Workspace") if "workspace.blood" in files else None
    if workspace:
        selected = _blood_members("workspace.blood", _blood_strings("workspace.blood", workspace, "members"), dirs)
    elif "package.blood" in files:
        selected = [""]
    else:
        _diagnostic_fail("blood.no_project", "resolver_inputs", "There is no `workspace.blood` or `package.blood` here.", "Declare `blood_workspace` in the directory that holds one.")
    members = {directory: _blood_package(_blood_join(directory, "package.blood"), files[_blood_join(directory, "package.blood")]) for directory in selected}
    by_name = {}
    for directory, member in members.items():
        if member["name"] in by_name:
            _diagnostic_fail("blood.duplicate_package", "resolver_inputs", "`" + by_name[member["name"]] + "` and `" + directory + "` both hold a package called `" + member["name"] + "`.", "Rename one of them.")
        by_name[member["name"]] = directory
    owner = ctx["label"]["name"]
    toolchain = owner + ".toolchain"
    packages = owner + ".packages"
    version = (workspace or {}).get("toolchain", "") or ("" if workspace else members[""]["toolchain"])
    targets = [{"name": toolchain, "kind": "blood_toolchain", "attrs": {"version": version, "checksums": ctx["attr"].get("checksums") or {}, "_default_build": False}}]
    grants = (workspace or {}).get("grants", [])
    if workspace and "package.blood" in files:
        grants = grants + _blood_manifest_parse("package.blood", files["package.blood"], "Package").get("grants", [])

    def describe(directory, step):
        order, external = _blood_closure(directory, members, by_name, step != "program")
        closure = []
        patterns = []
        excluded = []
        for path in order:
            prefix = path + "/" if path else ""
            nested = [other for other in dirs if other != path and other.startswith(prefix)]
            member = members[path]
            closure.append({"dir": path, "name": member["name"], "nested": nested, "batches": member["batches"], "link": member["link"]})
            own = path == directory
            patterns.append(_glob_literal(prefix) + ("**/*" if own and step == "test" or member["link"] else "**/*.blood"))
            if not (own and step != "program") and not member["batches"] and not any([other in order for other in nested]):
                excluded.extend([_glob_literal(prefix) + pattern for pattern in _BLOOD_TEST_FILES])
            excluded.extend([_glob_literal(other) + "/**" for other in nested if not any([kept == other or kept.startswith(other + "/") for kept in order])])
        if external:
            if "package.lock" not in files:
                _diagnostic_fail("blood.lock_required", "resolver_inputs", "`" + members[directory]["name"] + "` uses packages from outside this workspace, and there is no `package.lock`.", "Run `blood pkg lock` and commit `package.lock`.")
            patterns.append("package.lock")
        attrs = {
            "package": members[directory]["name"],
            "dir": directory,
            "srcs_exclude": _BLOOD_HIDDEN_FILES + _unique(excluded),
            "_members": json_encode(closure),
            "_external": external,
        }
        if workspace:
            direct = {name: True for name in external}
            kept = [grant for grant in grants if type(grant) == "dict" and grant.get("via") and grant["via"][0] in direct]
            attrs["_workspace"] = "Workspace {\n    members: " + _blood_render([path or "." for path in order]) + "\n    grants: " + _blood_render(kept) + "\n}\n"
        return (order, attrs, _unique(patterns), ["./" + toolchain] + (["./" + packages] if external else []))

    any_external = False
    roots = []
    tests = []
    for directory, member in members.items():
        name = member["name"]
        order, program, sources, deps = describe(directory, "program")
        checks = ["./" + members[path]["name"] + ".check" for path in order]
        if member["entry"]:
            program_name = name + ".program" if name == owner else name
            targets.append({
                "name": program_name,
                "kind": "blood_binary",
                "srcs": sources,
                "deps": deps,
                "attrs": dict(program, entry = member["entry"], clang = ctx["attr"].get("clang") or ""),
            })
            roots.append(program_name)
        _, attrs, sources, deps = describe(directory, "check")
        any_external = any_external or bool(attrs["_external"])
        targets.append({
            "name": name + ".check",
            "kind": "blood_package",
            "srcs": sources,
            "deps": deps,
            "dependencies": {"checks": [check for check in checks if check != "./" + name + ".check"]},
            "attrs": attrs,
        })
        roots.append(name + ".check")
        _, attrs, sources, deps = describe(directory, "test")
        data = ctx["attr"].get("test_data") or []
        targets.append({
            "name": name + ".test",
            "kind": "blood_test",
            "srcs": _unique(sources + data),
            "deps": deps,
            "attrs": dict(attrs, clang = ctx["attr"].get("clang") or "", data = data, env = ctx["attr"].get("test_env") or {}),
        })
        tests.append(name + ".test")
    if any_external:
        targets.append({
            "name": packages,
            "kind": "blood_packages",
            "srcs": [_blood_join(directory, "package.blood") for directory in members] + [path for path in ["workspace.blood", "package.lock"] if path in files],
            "deps": ["./" + toolchain],
            "attrs": {"_default_build": False},
        })
    return {"targets": targets, "roots": roots, "attrs": {"_default_test_roots": tests}}

def _blood_workspace_impl(ctx):
    return {"label_id": ctx["label"]["id"], "target_kind": "blood_workspace"}

_BLOOD_EXAMPLES = [example("blood-workspace-native-project", name = "Blood workspace", use_when = "Build, check, test and run the packages of a Blood workspace from its own manifests.")]
_BLOOD_PACKAGE_EXAMPLES = [example("blood-package-with-dependency", name = "Blood package with a dependency", use_when = "Build a single Blood package that uses a package from outside the project, pinned by package.lock.")]
_BLOOD_MANIFESTS = ["workspace.blood", "package.lock", "**/package.blood"]
_BLOOD_DEFAULT_BUILD = attr("_default_build", "bool", default = "true", docs = "Whether `struo build` without a target builds this one.", configurable = False)
_BLOOD_DEPS = dep("deps", ["blood_toolchain", "blood_packages"], "The compiler, and the packages fetched from outside the workspace.")
_BLOOD_CHECKS = dep("checks", ["blood_package"], "Checks of the workspace packages it is built from. They run at the same time.", waits = False)
_BLOOD_PACKAGE_ATTRS = [
    attr("package", "string", required = True, docs = "Name of the package in its `package.blood`.", configurable = False),
    attr("dir", "string", default = "", docs = "Directory of the package.", configurable = False),
    attr("srcs_exclude", "list<string>", default = "[]", docs = "Globs of files in `srcs` that cannot affect the result.", configurable = False),
    attr("_members", "string", default = "[]", docs = "Set by the resolver: the workspace packages it is built from.", configurable = False),
    attr("_external", "list<string>", default = "[]", docs = "Set by the resolver: the packages it takes from outside the workspace.", configurable = False),
    attr("_workspace", "string", docs = "Set by the resolver: a `workspace.blood` that lists only those packages.", configurable = False),
]
_BLOOD_CLANG_ATTR = attr("clang", "string", docs = "Clang to use, as a program name or path. Defaults to the newest one on `PATH`, from version " + str(_BLOOD_MINIMUM_CLANG) + ".", configurable = False)

blood_workspace = target_kind(
    docs = "A Blood workspace or package. Finds its packages, programs and tests in `workspace.blood` and `package.blood`.",
    attrs = [
        _BLOOD_CLANG_ATTR,
        attr("checksums", "map<string, string>", default = "{}", docs = "SHA-256 of the compiler archive for each platform, such as `linux-x86_64`. Only for a Blood release that Struo does not know.", configurable = False),
        attr("test_data", "list<string>", default = "[]", docs = "Globs of files outside a package that its tests read.", configurable = False),
        attr("test_env", "map<string, string>", default = "{}", docs = "Environment variables for the tests.", configurable = False),
        attr("resolver_inputs", "list<string>", default = _json_encode(_BLOOD_MANIFESTS), docs = "Manifests that describe the workspace.", configurable = False),
        attr("_default_test_roots", "list<string>", default = "[]", docs = "Set by the resolver: the tests of the workspace's packages.", configurable = False),
    ],
    deps = [dep("deps", ["blood_package", "blood_binary"], "The workspace's programs and package checks.")],
    verbs = [verb("build", [])],
    examples = _BLOOD_EXAMPLES + _BLOOD_PACKAGE_EXAMPLES,
    resolver = _blood_workspace_resolver,
    impl = _blood_workspace_impl,
)

blood_toolchain = target_kind(
    docs = "The Blood compiler that a workspace pins, downloaded for the computer that runs it. `blood_workspace` generates it.",
    attrs = [
        attr("version", "string", default = "", docs = "Release from the project's `toolchain` field.", configurable = False),
        attr("checksums", "map<string, string>", default = "{}", docs = "SHA-256 of the archive for each platform, when Struo does not know the release.", configurable = False),
        _BLOOD_DEFAULT_BUILD,
    ],
    providers = ["blood_toolchain"],
    verbs = [verb("build", ["default"])],
    examples = _BLOOD_EXAMPLES,
    impl = _blood_toolchain_impl,
)

blood_packages = target_kind(
    docs = "The packages that `package.lock` pins, fetched once for the whole workspace. `blood_workspace` generates it.",
    attrs = [_BLOOD_DEFAULT_BUILD],
    deps = [_BLOOD_DEPS],
    providers = ["blood_packages"],
    verbs = [verb("build", ["default"])],
    examples = _BLOOD_PACKAGE_EXAMPLES,
    impl = _blood_dependencies_impl,
)

blood_package = target_kind(
    docs = "Checks the types and ownership of one Blood package. `blood_workspace` generates it.",
    attrs = _BLOOD_PACKAGE_ATTRS,
    deps = [_BLOOD_DEPS, _BLOOD_CHECKS],
    providers = ["blood_package"],
    verbs = [verb("build", ["default"])],
    examples = _BLOOD_EXAMPLES,
    impl = _blood_check_impl,
)

blood_binary = target_kind(
    docs = "Builds the program of one Blood package. Every file of LLVM IR that the compiler writes is compiled and cached as a step of its own. `blood_workspace` generates it.",
    attrs = _BLOOD_PACKAGE_ATTRS + [
        attr("entry", "string", required = True, docs = "Main function, such as `app.main`.", configurable = False),
        attr("output_name", "string", docs = "File name of the program. Defaults to the package's name.", configurable = False),
        _BLOOD_CLANG_ATTR,
    ],
    deps = [_BLOOD_DEPS],
    providers = ["blood_binary", "struo_executable"],
    verbs = [verb("build", ["binary"]), verb("run", ["default"], ["binary"])],
    examples = _BLOOD_EXAMPLES,
    impl = _blood_binary_impl,
)

blood_test = target_kind(
    docs = "Runs the tests of one Blood package. `blood_workspace` generates it.",
    attrs = _BLOOD_PACKAGE_ATTRS + [
        _BLOOD_CLANG_ATTR,
        attr("data", "list<string>", default = "[]", docs = "Globs of files outside the package that the tests read.", configurable = False),
        attr("env", "map<string, string>", default = "{}", docs = "Environment variables for the tests.", configurable = False),
        attr("labels", "list<string>", default = "[]", docs = "Labels for choosing tests."),
        attr("timeout_ms", "int", docs = "Time limit for the whole package, in milliseconds.", configurable = False),
    ],
    deps = [_BLOOD_DEPS],
    providers = ["struo_test_info"],
    verbs = [verb("test", ["default", "test_results", "logs"])],
    examples = _BLOOD_EXAMPLES + _BLOOD_PACKAGE_EXAMPLES,
    impl = _blood_test_impl,
)

blood_workspace_file = native_project(
    target_kind = "blood_workspace",
    name = "blood_workspace_file",
    target_name = "blood",
    docs = "Recognizes a Blood workspace from workspace.blood.",
    markers = ["workspace.blood"],
    inputs = ["package.lock", "**/package.blood"],
    manifests = _BLOOD_MANIFESTS,
    exclude = _native_project_generated_dirs() + ["node_modules"],
    input_exclude = [".blood", ".git"],
    on_match = "stop",
)

blood_package_file = native_project(
    target_kind = "blood_workspace",
    name = "blood_package_file",
    target_name = "blood",
    docs = "Recognizes a single Blood package from package.blood.",
    markers = ["package.blood"],
    inputs = ["package.lock", "**/package.blood"],
    manifests = _BLOOD_MANIFESTS,
    exclude = _native_project_generated_dirs() + ["node_modules"],
    input_exclude = [".blood", ".git"],
    on_match = "stop",
    claimed_by = ["blood_workspace"],
)
