def _rust_codegen_backend(ctx):
    return _rust_codegen_backend_path(ctx, _rust_attr(ctx, "codegen_backend", "llvm"))

def _rust_codegen_backend_path(ctx, backend):
    return backend if backend in ("llvm", "forge") or _is_absolute_path(backend) else _workspace_absolute(_package_relative(ctx, backend))

def _rust_forge_plugin(ctx, rustc):
    explicit = host_env("FORGE_BACKEND")
    if explicit:
        return explicit
    home = host_env("FORGE_HOME") or ((host_env("HOME") or "") + "/.forge")
    directory = home.rstrip("/") + "/backend"
    filename = "rustc_codegen_forge.dll" if host_os() == "windows" else "librustc_codegen_forge." + ("dylib" if host_os() == "macos" else "so")
    version = _rustc_verbose_version(rustc).split("\n")[0]
    candidates = [directory]
    if host_directory_exists(directory):
        candidates.extend([directory + "/" + name for name in sorted(host_read_dir(directory)) if host_directory_exists(directory + "/" + name)])
    for candidate in candidates:
        plugin = candidate + "/" + filename
        marker = candidate + "/" + filename.rsplit(".", 1)[0] + ".rustc-version"
        if host_file_exists(plugin) and host_file_exists(marker) and host_file_read(marker).split("\n")[0] == version:
            return plugin
    _diagnostic_fail("rust.codegen_backend_missing", "codegen_backend", "No installed Forge backend matches " + version, "Install Forge and run `forge setup` with the selected Rust toolchain, or set FORGE_BACKEND to its matching plugin.")

def _rust_codegen_configuration(ctx, rustc, crate_type, test, env):
    backend = _rust_codegen_backend(ctx)
    if backend == "llvm" or crate_type == "proc-macro" or _rust_attr(ctx, "_cargo_host_tool", False):
        return ([], "", 1)
    if _rust_attr(ctx, "coverage", False) or (test and _rust_attr(ctx, "coverage_per_test", False)):
        _diagnostic_fail("rust.codegen_backend_coverage", "codegen_backend", "LLVM coverage requires the LLVM backend", "Select codegen_backend = \"llvm\" for coverage builds.")
    if _rust_codegen_flag(_rust_codegen_flags(ctx), "lto") not in ("", "off", "no", "false", "n", "0") or not _rust_attr(ctx, "_cargo_local_state_supported", True):
        _diagnostic_fail("rust.codegen_backend_lto", "codegen_backend", "External codegen backends do not support Struo's LTO configuration", "Disable LTO or select codegen_backend = \"llvm\".")
    execution = execution_context()
    if execution and (execution.get("executor") or execution.get("provider")) != "local":
        _diagnostic_fail("rust.codegen_backend_execution", "codegen_backend", "External Rust codegen backends currently require local execution", "Use local execution; compiled outputs can still use Struo's shared cache.")
    plugin = _rust_forge_plugin(ctx, rustc) if backend == "forge" else backend
    if not host_file_exists(plugin):
        _diagnostic_fail("rust.codegen_backend_missing", "codegen_backend", "Rust codegen plugin not found: " + plugin, "Set codegen_backend to \"llvm\", \"forge\", or the path of an installed plugin matching rustc.")
    if env.get("RUSTC_BOOTSTRAP") == "-1":
        _diagnostic_fail("rust.codegen_backend_bootstrap", "codegen_backend", "RUSTC_BOOTSTRAP=-1 disables the codegen backend interface", "Select codegen_backend = \"llvm\" or remove RUSTC_BOOTSTRAP=-1 from the compiler environment.")
    env["RUSTC_BOOTSTRAP"] = "1"
    args = ["-Zcodegen-backend=" + plugin]
    jobs = 1
    if backend == "forge":
        env["FORGE_LTO"] = "0"
        if not _rust_attr(ctx, "_cargo_source_root", "") and not _rust_attr(ctx, "source", ""):
            requested = host_env("FORGE_CODEGEN_THREADS") or "1"
            if not requested.isdigit() or int(requested, 10) < 1:
                _diagnostic_fail("rust.codegen_threads", "codegen_backend", "FORGE_CODEGEN_THREADS must be a positive integer", "Set FORGE_CODEGEN_THREADS to the CPU slots available for one workspace crate, or unset it.")
            jobs = int(requested, 10)
        env["FORGE_CODEGEN_THREADS"] = str(jobs)
        if jobs > 1 and crate_type == "rlib" and not test and _rust_codegen_flag(_rust_codegen_flags(ctx), "opt-level") not in ("", "0"):
            if not any([flag.startswith(("-Zthreads", "threads=", "--jobs", "-j")) for flag in _rust_user_flags(ctx)]):
                args.append("-Zthreads=" + str(jobs))
    return (args, "\x00struo.rust.codegen.v1\x00" + host_file_sha256(plugin), jobs)

# Front-end threads change how fast rustc checks a crate, not what it writes.
# The count is a declared constant rather than the host's core count, so every
# machine keys the crate the same way. On compilers that only accept the option
# on nightly, scope `RUSTC_BOOTSTRAP` to this crate and pass
# `-Z allow-features=` so unstable `#![feature(...)]` gates remain rejected.
def _rust_frontend_threads_args(ctx, identity, crate_name, env, backend_args):
    threads = _rust_attr(ctx, "frontend_threads", 1)
    if threads < 1:
        fail(ctx["label"]["id"] + ": frontend_threads must be positive")
    previous = ""
    for flag in _rust_user_flags(ctx) + backend_args:
        if flag.startswith("-Zthreads") or (previous == "-Z" and flag.startswith("threads")):
            return []
        previous = flag
    release = _rustc_release_version(identity)
    bootstrap = env.get("RUSTC_BOOTSTRAP")
    if threads == 1 or not release or bootstrap in ("-1", "0"):
        return []
    args = ["-Zthreads=" + str(threads)]
    if release[2] or bootstrap == "1" or (bootstrap and crate_name in bootstrap.split(",")):
        return args
    if bootstrap:
        return []
    env["RUSTC_BOOTSTRAP"] = crate_name
    return args + ["-Zallow-features="]

def _cargo_codegen_attrs(attrs, shared):
    name = attrs.get("package_name") or attrs.get("cargo_package") or ""
    version = attrs.get("version") or (attrs.get("rustc_env") or {}).get("CARGO_PKG_VERSION") or ""
    overrides = shared.get("codegen_backend_overrides") or {}
    attrs["codegen_backend"] = overrides.get(name + "@" + version, overrides.get(name, shared.get("codegen_backend", "llvm")))

_RUST_CODEGEN_ATTR = attr("codegen_backend", "string", default = "llvm", docs = "Rust codegen backend: llvm (default), forge (installed with forge setup), or a plugin path relative to this package or absolute. External plugins require local execution and an exact rustc match. Build scripts and procedural macros keep LLVM but can link compatible native Forge dependencies.")
_CARGO_CODEGEN_OVERRIDES_ATTR = attr("codegen_backend_overrides", "map<string, string>", default = "{}", docs = "Package name or name@version to codegen backend overrides. Use llvm to exclude packages unsupported by an external backend.", configurable = False)
_RUST_FRONTEND_THREADS_ATTR = attr("frontend_threads", "int", default = "1", docs = "Threads rustc uses to parse, check and analyze one crate, passed as `-Zthreads`. Values above 1 shorten cold builds of large crates and use more CPU time in total. The option is unstable in rustc; on stable toolchains Struo enables it for that crate's compile only and keeps unstable language features rejected.", configurable = False)
