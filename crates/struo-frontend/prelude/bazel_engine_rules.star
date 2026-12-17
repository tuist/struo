# Built-in Bazel language rulesets and providers executed inside the pure-Starlark
# Bazel engine: Shell (sh_*), C/C++ (cc_* + CcInfo + cc_common), Python (py_* + PyInfo),
# Go (go_* + GoInfo), and Rust (rust_* + CrateInfo).

_BAZEL_ENGINE_API_LANG_RULES = r'''
# --- Built-in language providers & toolchains -------------------------------

CcInfo = _builtin_provider("CcInfo")
CompilationContext = _builtin_provider("CompilationContext")
LinkingContext = _builtin_provider("LinkingContext")
LinkerInput = _builtin_provider("LinkerInput")
LibraryToLink = _builtin_provider("LibraryToLink")
CcToolchainInfo = _builtin_provider("CcToolchainInfo")
PyInfo = _builtin_provider("PyInfo")
PyRuntimeInfo = _builtin_provider("PyRuntimeInfo")
GoInfo = _builtin_provider("GoInfo")
CrateInfo = _builtin_provider("CrateInfo")
BuildScriptInfo = _builtin_provider("BuildScriptInfo")
ProtoInfo = _builtin_provider("ProtoInfo")
JavaInfo = _builtin_provider("JavaInfo")
SwiftInfo = _builtin_provider("SwiftInfo")
AndroidInfo = _builtin_provider("AndroidInfo")

def _dedup(items):
    out = []
    seen = {}
    for item in items:
        if item not in seen:
            seen[item] = True
            out.append(item)
    return out

def _as_depset(val, order = "default"):
    if val == None:
        return depset(order = order)
    if _depset_data(val) != None:
        return val
    return depset(list(val), order = order)

# --- cc_common --------------------------------------------------------------

def _cc_create_compilation_context(
    headers = None,
    system_includes = None,
    includes = None,
    quote_includes = None,
    framework_includes = None,
    defines = None,
    local_defines = None,
    direct_textual_headers = [],
    direct_public_headers = [],
    direct_private_headers = [],
    external_includes = None,
    **kwargs
):
    hdr_ds = _as_depset(headers)
    direct_hdrs = list(direct_public_headers) + list(direct_private_headers) + list(direct_textual_headers)
    return CompilationContext(
        headers = hdr_ds,
        direct_headers = direct_hdrs if direct_hdrs else hdr_ds.to_list(),
        direct_public_headers = list(direct_public_headers),
        direct_private_headers = list(direct_private_headers),
        direct_textual_headers = list(direct_textual_headers),
        defines = _as_depset(defines),
        local_defines = _as_depset(local_defines),
        includes = _as_depset(includes),
        quote_includes = _as_depset(quote_includes),
        system_includes = _as_depset(system_includes),
        framework_includes = _as_depset(framework_includes),
        external_includes = _as_depset(external_includes),
    )

def _cc_merge_compilation_contexts(compilation_contexts = []):
    return CompilationContext(
        headers = depset(transitive = [c.headers for c in compilation_contexts if c != None]),
        direct_headers = [],
        direct_public_headers = [],
        direct_private_headers = [],
        direct_textual_headers = [],
        defines = depset(transitive = [c.defines for c in compilation_contexts if c != None]),
        local_defines = depset(),
        includes = depset(transitive = [c.includes for c in compilation_contexts if c != None]),
        quote_includes = depset(transitive = [c.quote_includes for c in compilation_contexts if c != None]),
        system_includes = depset(transitive = [c.system_includes for c in compilation_contexts if c != None]),
        framework_includes = depset(transitive = [c.framework_includes for c in compilation_contexts if c != None]),
        external_includes = depset(transitive = [c.external_includes for c in compilation_contexts if c != None]),
    )

def _cc_create_library_to_link(
    actions = None,
    feature_configuration = None,
    cc_toolchain = None,
    static_library = None,
    pic_static_library = None,
    dynamic_library = None,
    interface_library = None,
    alwayslink = False,
    objects = None,
    pic_objects = None,
    **kwargs
):
    return LibraryToLink(
        static_library = static_library,
        pic_static_library = pic_static_library,
        dynamic_library = dynamic_library,
        interface_library = interface_library,
        alwayslink = bool(alwayslink),
        objects = list(objects or []),
        pic_objects = list(pic_objects or []),
    )

def _cc_create_linker_input(
    owner = None,
    libraries = None,
    user_link_flags = None,
    additional_inputs = None,
    linkstamps = None,
    **kwargs
):
    libs = libraries.to_list() if _depset_data(libraries) != None else list(libraries or [])
    flags = user_link_flags.to_list() if _depset_data(user_link_flags) != None else list(user_link_flags or [])
    addl = additional_inputs.to_list() if _depset_data(additional_inputs) != None else list(additional_inputs or [])
    return LinkerInput(
        owner = owner,
        libraries = libs,
        user_link_flags = flags,
        additional_inputs = addl,
    )

def _cc_create_linking_context(linker_inputs = None, **kwargs):
    return LinkingContext(linker_inputs = _as_depset(linker_inputs, order = "topological"))

def _cc_merge_linking_contexts(linking_contexts = []):
    return LinkingContext(
        linker_inputs = depset(
            order = "topological",
            transitive = [c.linker_inputs for c in linking_contexts if c != None],
        ),
    )

def _cc_merge_cc_infos(direct_cc_infos = [], cc_infos = []):
    all_infos = list(direct_cc_infos) + list(cc_infos)
    return CcInfo(
        compilation_context = _cc_merge_compilation_contexts([i.compilation_context for i in all_infos if i != None]),
        linking_context = _cc_merge_linking_contexts([i.linking_context for i in all_infos if i != None]),
    )

def _cc_tool(name):
    tools = _CONFIG.get("tools", {})
    if name in tools and tools[name]:
        return tools[name]
    defaults = {
        "cc": "/usr/bin/cc",
        "cxx": "/usr/bin/c++",
        "ar": "/usr/bin/ar",
        "ld": "/usr/bin/c++",
        "strip": "/usr/bin/strip",
        "python3": "/usr/bin/python3",
        "bash": "/bin/bash",
        "go": "go",
        "rustc": "rustc",
    }
    return defaults.get(name, name)

def _cc_default_toolchain():
    return CcToolchainInfo(
        compiler = _CONFIG.get("cc_compiler", "gcc"),
        cpu = _CONFIG.get("cpu", "k8"),
        sysroot = "",
        built_in_include_directories = [],
        all_files = _empty_depset(),
        ar_executable = _cc_tool("ar"),
        compiler_executable = _cc_tool("cc"),
        cxx_executable = _cc_tool("cxx"),
        ld_executable = _cc_tool("cxx"),
        strip_executable = _cc_tool("strip"),
        target_gnu_system_name = _CONFIG.get("target_triplet", "x86_64-unknown-linux-gnu"),
    )

def _cc_configure_features(ctx = None, cc_toolchain = None, requested_features = [], unsupported_features = []):
    enabled = {f: True for f in requested_features if f not in unsupported_features}
    return struct(enabled = enabled, unsupported = list(unsupported_features))

def _cc_is_enabled(feature_configuration, feature_name):
    return feature_name in feature_configuration.enabled

def _cc_get_tool_for_action(feature_configuration, action_name):
    if action_name in ["c-compile"]:
        return _cc_tool("cc")
    if action_name in ["c++-compile", "c++-link-executable", "c++-link-dynamic-library", "c++-link-nodeps-dynamic-library"]:
        return _cc_tool("cxx")
    if action_name == "c++-link-static-library":
        return _cc_tool("ar")
    if action_name == "strip":
        return _cc_tool("strip")
    return _cc_tool("cc")

cc_common = struct(
    create_compilation_context = _cc_create_compilation_context,
    merge_compilation_contexts = _cc_merge_compilation_contexts,
    create_library_to_link = _cc_create_library_to_link,
    create_linker_input = _cc_create_linker_input,
    create_linking_context = _cc_create_linking_context,
    merge_linking_contexts = _cc_merge_linking_contexts,
    merge_cc_infos = _cc_merge_cc_infos,
    configure_features = _cc_configure_features,
    is_enabled = _cc_is_enabled,
    get_tool_for_action = _cc_get_tool_for_action,
    CcToolchainInfo = CcToolchainInfo,
)

# --- Shell rules (sh_library, sh_binary, sh_test) ---------------------------

def _sh_runfiles_and_env(ctx, configured, state, extra_files = []):
    data_targets = ctx.attr.data
    dep_targets = ctx.attr.deps
    src_files = ctx.files.srcs
    runfiles = ctx.runfiles(files = list(extra_files) + list(src_files), collect_default = True, collect_data = True)
    env = {}
    for k, v in (getattr(ctx.attr, "env", None) or {}).items():
        env[k] = _expand_location_text(state, configured, v)
    env_inherit = list(getattr(ctx.attr, "env_inherit", None) or [])
    return (runfiles, env, env_inherit)

def _sh_library_impl(ctx, configured, state):
    files = depset(ctx.files.srcs)
    runfiles, _, _ = _sh_runfiles_and_env(ctx, configured, state)
    return [DefaultInfo(files = files, runfiles = runfiles)]

def _sh_executable_impl(ctx, configured, state):
    srcs = ctx.files.srcs
    if len(srcs) != 1:
        _fail(str(ctx.label) + ": sh_binary/sh_test 'srcs' must contain exactly one file, got " + str(len(srcs)))
    src = srcs[0]
    exe = ctx.outputs.executable
    if _file_data(src)["path"] != _file_data(exe)["path"]:
        ctx.actions.symlink(output = exe, target_file = src, is_executable = True)
    runfiles, env, env_inherit = _sh_runfiles_and_env(ctx, configured, state, extra_files = [exe])
    providers = [DefaultInfo(files = depset([exe]), executable = exe, runfiles = runfiles)]
    if env or env_inherit:
        providers.append(RunEnvironmentInfo(environment = env, inherited_environment = env_inherit))
    return providers

# --- C/C++ rules (cc_library, cc_binary, cc_test, cc_import, cc_shared_library) ---

_C_EXTENSIONS = [".c"]
_CPP_EXTENSIONS = [".cc", ".cpp", ".cxx", ".c++", ".C", ".mm"]
_ASM_EXTENSIONS = [".S", ".s", ".asm"]
_HDR_EXTENSIONS = [".h", ".hh", ".hpp", ".hxx", ".h++", ".inc", ".inl", ".tcc"]
_OBJ_EXTENSIONS = [".o", ".pic.o", ".lo"]
_LIB_EXTENSIONS = [".a", ".so", ".dylib"]

def _cc_is_source(path):
    for ext in _C_EXTENSIONS + _CPP_EXTENSIONS + _ASM_EXTENSIONS:
        if path.endswith(ext):
            return True
    return False

def _cc_is_cpp(path):
    for ext in _CPP_EXTENSIONS:
        if path.endswith(ext):
            return True
    return False

def _cc_is_c(path):
    return path.endswith(".c")

def _cc_is_header(path):
    for ext in _HDR_EXTENSIONS:
        if path.endswith(ext):
            return True
    return False

def _cc_stem(path):
    base = _basename(path)
    if "." in base:
        return base.rsplit(".", 1)[0]
    return base

def _cc_expand_flags(ctx, configured, state, flags):
    out = []
    for f in flags:
        expanded = _expand_locations(state, configured, f, configured["targets_by_label"], "execpath")
        out.append(expanded)
    return out

def _cc_virtual_includes(ctx, configured, state, hdrs, strip_prefix, include_prefix):
    if not strip_prefix and not include_prefix:
        return (list(hdrs), [])
    repo, package, name = _split_canonical(configured["label"])
    virtual_root = _join(configured["config"]["bin"], _repo_root(repo), package, "_virtual_includes", name)
    strip = strip_prefix.strip("/") if strip_prefix else ""
    prefix = include_prefix.strip("/") if include_prefix else ""
    virtual_hdrs = []
    for hdr in hdrs:
        fdata = _file_data(hdr)
        # Path relative to repository root (for external repos) or workspace root
        rel = fdata["short_path"]
        if rel.startswith("../"):
            # "../repo/pkg/hdr.h" -> "pkg/hdr.h"
            parts = rel.split("/", 2)
            rel = parts[2] if len(parts) == 3 else parts[-1]
        if strip_prefix:
            if strip_prefix.startswith("/"):
                # Repo-root-relative strip
                if strip and rel.startswith(strip + "/"):
                    rel = rel[len(strip) + 1:]
            else:
                # Package-relative strip
                pkg_prefix = _join(package, strip)
                if pkg_prefix and rel.startswith(pkg_prefix + "/"):
                    rel = rel[len(pkg_prefix) + 1:]
        elif package and rel.startswith(package + "/"):
            # When only include_prefix is set without strip_include_prefix, Bazel
            # strips the package path if include_prefix is set, or keeps repo-relative.
            rel = rel[len(package) + 1:]
        vrel = _join(prefix, rel) if prefix else rel
        vfile = ctx.actions.declare_file(_join("_virtual_includes", name, vrel))
        ctx.actions.symlink(output = vfile, target_file = hdr)
        virtual_hdrs.append(vfile)
    return (virtual_hdrs, [virtual_root])

def _cc_include_dirs(ctx, configured, includes_attr):
    repo, package, _ = _split_canonical(configured["label"])
    repo_root = _repo_root(repo)
    bin_root = configured["config"]["bin"]
    dirs = []
    for inc in includes_attr:
        cleaned = inc.strip("/")
        if cleaned == "." or cleaned == "":
            rel = package
        else:
            rel = _join(package, cleaned)
        src_dir = _join(repo_root, rel) if (repo_root or rel) else "."
        gen_dir = _join(bin_root, repo_root, rel)
        dirs.append(src_dir)
        dirs.append(gen_dir)
    return dirs

def _cc_quote_dirs(configured):
    repo, _, _ = _split_canonical(configured["label"])
    repo_root = _repo_root(repo)
    bin_root = configured["config"]["bin"]
    dirs = [".", bin_root]
    if repo_root:
        dirs.append(repo_root)
        dirs.append(_join(bin_root, repo_root))
    return _dedup(dirs)

def _cc_compile_sources(ctx, configured, state, compile_srcs, comp_ctx, copts, conlyopts, cxxopts, local_defines):
    config = configured["config"]
    mode = config["compilation_mode"]
    is_macos = _CONFIG.get("os", "linux") == "macos"
    objs = []
    all_headers = comp_ctx.headers
    quote_inc = _dedup(comp_ctx.quote_includes.to_list())
    sys_inc = _dedup(comp_ctx.system_includes.to_list() + comp_ctx.includes.to_list())
    ext_inc = _dedup(comp_ctx.external_includes.to_list())
    defines = _dedup(comp_ctx.defines.to_list() + list(local_defines))
    seen_stems = {}
    repo, package, name = _split_canonical(configured["label"])

    rc_copts = config.get("copts", [])
    rc_cxxopts = config.get("cxxopts", [])
    rc_conlyopts = config.get("conlyopts", [])

    for src in compile_srcs:
        src_path = _file_data(src)["path"]
        stem = _cc_stem(src_path)
        idx = seen_stems.get(stem, 0)
        seen_stems[stem] = idx + 1
        obj_rel = _join("_objs", name, (str(idx) + "/" if idx > 0 else "") + stem + ".pic.o")
        obj = ctx.actions.declare_file(obj_rel)
        is_cpp = _cc_is_cpp(src_path)
        compiler = _cc_tool("cxx") if is_cpp else _cc_tool("cc")
        argv = [compiler]
        if mode == "opt":
            argv.extend(["-O2", "-DNDEBUG"])
        elif mode == "dbg":
            argv.append("-g")
        argv.extend([
            "-fPIC",
            "-U_FORTIFY_SOURCE",
            '-D__DATE__="redacted"',
            '-D__TIMESTAMP__="redacted"',
            '-D__TIME__="redacted"',
            "-Wno-builtin-macro-redefined",
        ])
        if not is_macos:
            argv.append("-frandom-seed=" + _file_data(obj)["path"])
        for d in defines:
            argv.append("-D" + d)
        for q in quote_inc:
            argv.extend(["-iquote", q])
        for inc in sys_inc:
            argv.extend(["-isystem" if inc in ext_inc else "-I", inc])
        # Apply user/rc flags
        user_flags = list(rc_copts) + (list(rc_cxxopts) if is_cpp else list(rc_conlyopts)) + list(copts) + (list(cxxopts) if is_cpp else list(conlyopts))
        has_std = any([f.startswith("-std=") for f in user_flags])
        if is_cpp and not has_std:
            argv.append("-std=c++17")
        argv.extend(user_flags)
        argv.extend(["-c", src_path, "-o", _file_data(obj)["path"]])
        _record_action(state, configured, config, {
            "mnemonic": "CppCompile",
            "kind": "spawn",
            "arguments": argv,
            "inputs": depset([src], transitive = [all_headers]),
            "outputs": [obj],
            "env": {"PATH": _DEFAULT_PATH},
            "execution_info": {},
        })
        objs.append(obj)
    return objs

def _cc_archive_objects(ctx, configured, state, objs, lib_name):
    config = configured["config"]
    archive = ctx.actions.declare_file("lib" + lib_name + ".a")
    is_macos = _CONFIG.get("os", "linux") == "macos"
    ar_flags = "rcs" if is_macos else "rcsD"
    argv = [_cc_tool("ar"), ar_flags, _file_data(archive)["path"]] + [_file_data(o)["path"] for o in objs]
    _record_action(state, configured, config, {
        "mnemonic": "CppArchive",
        "kind": "spawn",
        "arguments": argv,
        "inputs": depset(objs),
        "outputs": [archive],
        "env": {"PATH": _DEFAULT_PATH, "ZERO_AR_DATE": "1"},
        "execution_info": {},
    })
    return archive

def _cc_link_executable(ctx, configured, state, own_objs, linking_context, linkopts, output_file, is_shared = False):
    config = configured["config"]
    is_macos = _CONFIG.get("os", "linux") == "macos"
    linker = _cc_tool("cxx")
    argv = [linker]
    if is_shared:
        argv.append("-shared")
    argv.extend(["-o", _file_data(output_file)["path"]])
    inputs = list(own_objs)
    for o in own_objs:
        argv.append(_file_data(o)["path"])
    # Linker inputs are in topological order (dependents before dependencies)
    linker_flags = []
    for li in linking_context.linker_inputs.to_list():
        for lib in li.libraries:
            arc = lib.pic_static_library or lib.static_library or lib.dynamic_library or lib.interface_library
            if arc == None:
                continue
            inputs.append(arc)
            arc_path = _file_data(arc)["path"]
            if lib.alwayslink and (lib.pic_static_library != None or lib.static_library != None):
                if is_macos:
                    argv.extend(["-Wl,-force_load," + arc_path])
                else:
                    argv.extend(["-Wl,--whole-archive", arc_path, "-Wl,--no-whole-archive"])
            else:
                argv.append(arc_path)
        for f in li.user_link_flags:
            linker_flags.append(f)
        inputs.extend(li.additional_inputs)
    argv.extend(config.get("linkopts", []))
    argv.extend(linkopts)
    argv.extend(linker_flags)
    if not is_macos:
        argv.extend(["-lm", "-pthread"])
    _record_action(state, configured, config, {
        "mnemonic": "CppLink",
        "kind": "spawn",
        "arguments": argv,
        "inputs": depset(inputs),
        "outputs": [output_file],
        "env": {"PATH": _DEFAULT_PATH},
        "execution_info": {},
    })

def _cc_library_impl(ctx, configured, state):
    repo, package, name = _split_canonical(configured["label"])
    srcs = ctx.files.srcs
    hdrs = ctx.files.hdrs
    textual_hdrs = ctx.files.textual_hdrs
    compile_srcs = [f for f in srcs if _cc_is_source(_file_data(f)["path"])]
    private_hdrs = [f for f in srcs if _cc_is_header(_file_data(f)["path"])]
    prebuilt_objs = [f for f in srcs if any([_file_data(f)["path"].endswith(ext) for ext in _OBJ_EXTENSIONS])]
    prebuilt_libs = [f for f in srcs if any([_file_data(f)["path"].endswith(ext) for ext in _LIB_EXTENSIONS])]

    virtual_hdrs, virtual_inc_dirs = _cc_virtual_includes(
        ctx, configured, state, hdrs, ctx.attr.strip_include_prefix, ctx.attr.include_prefix
    )
    own_inc_dirs = _cc_include_dirs(ctx, configured, ctx.attr.includes) + virtual_inc_dirs
    own_quote_dirs = _cc_quote_dirs(configured)
    dep_cc_infos = [t[CcInfo] for t in ctx.attr.deps if CcInfo in t]
    impl_dep_cc_infos = [t[CcInfo] for t in ctx.attr.implementation_deps if CcInfo in t]

    # Public CompilationContext: in Bazel, headers in `srcs` (private_hdrs) remain in
    # `compilation_context.headers` so public `hdrs` can transitively `#include` them.
    pub_comp = _cc_create_compilation_context(
        headers = depset(
            list(hdrs) + list(virtual_hdrs) + list(textual_hdrs) + list(private_hdrs),
            transitive = [i.compilation_context.headers for i in dep_cc_infos],
        ),
        direct_public_headers = list(hdrs) + list(virtual_hdrs),
        direct_private_headers = list(private_hdrs),
        direct_textual_headers = list(textual_hdrs),
        defines = depset(ctx.attr.defines, transitive = [i.compilation_context.defines for i in dep_cc_infos]),
        includes = depset(own_inc_dirs, transitive = [i.compilation_context.includes for i in dep_cc_infos]),
        quote_includes = depset(own_quote_dirs, transitive = [i.compilation_context.quote_includes for i in dep_cc_infos]),
        system_includes = depset(own_inc_dirs if repo != "" else [], transitive = [i.compilation_context.system_includes for i in dep_cc_infos]),
        external_includes = depset(own_inc_dirs if repo != "" else [], transitive = [i.compilation_context.external_includes for i in dep_cc_infos]),
    )
    # Private CompilationContext used when compiling THIS library's sources
    compile_comp = _cc_create_compilation_context(
        headers = depset(
            private_hdrs,
            transitive = [pub_comp.headers] + [i.compilation_context.headers for i in impl_dep_cc_infos],
        ),
        defines = depset(
            ctx.attr.local_defines,
            transitive = [pub_comp.defines] + [i.compilation_context.defines for i in impl_dep_cc_infos],
        ),
        includes = depset(transitive = [pub_comp.includes] + [i.compilation_context.includes for i in impl_dep_cc_infos]),
        quote_includes = depset(transitive = [pub_comp.quote_includes] + [i.compilation_context.quote_includes for i in impl_dep_cc_infos]),
        system_includes = depset(transitive = [pub_comp.system_includes] + [i.compilation_context.system_includes for i in impl_dep_cc_infos]),
        external_includes = depset(transitive = [pub_comp.external_includes] + [i.compilation_context.external_includes for i in impl_dep_cc_infos]),
    )

    copts = _cc_expand_flags(ctx, configured, state, ctx.attr.copts)
    conlyopts = _cc_expand_flags(ctx, configured, state, ctx.attr.conlyopts)
    cxxopts = _cc_expand_flags(ctx, configured, state, ctx.attr.cxxopts)
    linkopts = _cc_expand_flags(ctx, configured, state, ctx.attr.linkopts)

    objs = _cc_compile_sources(ctx, configured, state, compile_srcs, compile_comp, copts, conlyopts, cxxopts, ctx.attr.local_defines) + prebuilt_objs
    out_files = []
    own_libs = []
    if objs:
        archive = _cc_archive_objects(ctx, configured, state, objs, name)
        out_files.append(archive)
        own_libs.append(_cc_create_library_to_link(
            static_library = archive,
            pic_static_library = archive,
            alwayslink = ctx.attr.alwayslink,
            objects = objs,
            pic_objects = objs,
        ))
    for lib_file in prebuilt_libs:
        if _file_data(lib_file)["path"].endswith(".a"):
            own_libs.append(_cc_create_library_to_link(static_library = lib_file, pic_static_library = lib_file, alwayslink = ctx.attr.alwayslink))
        else:
            own_libs.append(_cc_create_library_to_link(dynamic_library = lib_file))

    direct_linker_inputs = []
    if own_libs or linkopts or ctx.files.additional_linker_inputs:
        direct_linker_inputs.append(_cc_create_linker_input(
            owner = ctx.label,
            libraries = own_libs,
            user_link_flags = linkopts,
            additional_inputs = ctx.files.additional_linker_inputs,
        ))
    all_link_deps = dep_cc_infos + impl_dep_cc_infos
    linking_ctx = _cc_create_linking_context(
        linker_inputs = depset(
            direct_linker_inputs,
            order = "topological",
            transitive = [i.linking_context.linker_inputs for i in all_link_deps],
        ),
    )
    runfiles = ctx.runfiles(collect_data = True, collect_default = True)
    return [
        DefaultInfo(files = depset(out_files), runfiles = runfiles),
        CcInfo(compilation_context = pub_comp, linking_context = linking_ctx),
    ]

def _cc_binary_or_test_impl(ctx, configured, state):
    repo, package, name = _split_canonical(configured["label"])
    srcs = ctx.files.srcs
    compile_srcs = [f for f in srcs if _cc_is_source(_file_data(f)["path"])]
    private_hdrs = [f for f in srcs if _cc_is_header(_file_data(f)["path"])]
    prebuilt_objs = [f for f in srcs if any([_file_data(f)["path"].endswith(ext) for ext in _OBJ_EXTENSIONS])]
    dep_cc_infos = [t[CcInfo] for t in ctx.attr.deps if CcInfo in t]

    own_inc_dirs = _cc_include_dirs(ctx, configured, ctx.attr.includes)
    own_quote_dirs = _cc_quote_dirs(configured)
    compile_comp = _cc_create_compilation_context(
        headers = depset(private_hdrs, transitive = [i.compilation_context.headers for i in dep_cc_infos]),
        defines = depset(ctx.attr.defines + ctx.attr.local_defines, transitive = [i.compilation_context.defines for i in dep_cc_infos]),
        includes = depset(own_inc_dirs, transitive = [i.compilation_context.includes for i in dep_cc_infos]),
        quote_includes = depset(own_quote_dirs, transitive = [i.compilation_context.quote_includes for i in dep_cc_infos]),
        system_includes = depset(transitive = [i.compilation_context.system_includes for i in dep_cc_infos]),
        external_includes = depset(transitive = [i.compilation_context.external_includes for i in dep_cc_infos]),
    )
    copts = _cc_expand_flags(ctx, configured, state, ctx.attr.copts)
    conlyopts = _cc_expand_flags(ctx, configured, state, ctx.attr.conlyopts)
    cxxopts = _cc_expand_flags(ctx, configured, state, ctx.attr.cxxopts)
    linkopts = _cc_expand_flags(ctx, configured, state, ctx.attr.linkopts)

    objs = _cc_compile_sources(ctx, configured, state, compile_srcs, compile_comp, copts, conlyopts, cxxopts, ctx.attr.local_defines) + prebuilt_objs
    linking_ctx = _cc_merge_linking_contexts([i.linking_context for i in dep_cc_infos])
    exe = ctx.outputs.executable
    is_shared = bool(getattr(ctx.attr, "linkshared", False))
    _cc_link_executable(ctx, configured, state, objs, linking_ctx, linkopts, exe, is_shared = is_shared)

    runfiles = ctx.runfiles(files = [exe], collect_data = True, collect_default = True)
    providers = [DefaultInfo(files = depset([exe]), executable = exe, runfiles = runfiles)]
    env = {k: _expand_location_text(state, configured, v) for k, v in (getattr(ctx.attr, "env", None) or {}).items()}
    env_inherit = list(getattr(ctx.attr, "env_inherit", None) or [])
    if env or env_inherit:
        providers.append(RunEnvironmentInfo(environment = env, inherited_environment = env_inherit))
    return providers

def _cc_import_impl(ctx, configured, state):
    hdrs = ctx.files.hdrs
    own_inc_dirs = _cc_include_dirs(ctx, configured, ctx.attr.includes)
    comp = _cc_create_compilation_context(
        headers = depset(hdrs),
        direct_public_headers = hdrs,
        includes = depset(own_inc_dirs),
        quote_includes = depset(_cc_quote_dirs(configured)),
    )
    libs = []
    if ctx.file.static_library or ctx.file.pic_static_library or ctx.file.shared_library or ctx.file.interface_library:
        libs.append(_cc_create_library_to_link(
            static_library = ctx.file.static_library,
            pic_static_library = ctx.file.pic_static_library,
            dynamic_library = ctx.file.shared_library,
            interface_library = ctx.file.interface_library,
            alwayslink = ctx.attr.alwayslink,
        ))
    li = _cc_create_linker_input(owner = ctx.label, libraries = libs)
    out_files = [f for f in [ctx.file.static_library, ctx.file.pic_static_library, ctx.file.shared_library, ctx.file.interface_library] if f != None]
    return [
        DefaultInfo(files = depset(out_files)),
        CcInfo(compilation_context = comp, linking_context = _cc_create_linking_context([li])),
    ]

def _cc_toolchain_alias_impl(ctx, configured, state):
    tc = _cc_default_toolchain()
    return [DefaultInfo(files = _empty_depset()), tc, ToolchainInfo(cc_toolchain = tc)]

# --- Python rules (py_library, py_binary, py_test, py_runtime) --------------

def _py_imports(configured, imports_attr):
    repo, package, _ = _split_canonical(configured["label"])
    prefix = repo if repo else "_main"
    out = []
    for imp in imports_attr:
        cleaned = imp.strip("/")
        if cleaned == "." or cleaned == "":
            rel = package
        else:
            rel = _join(package, cleaned)
        out.append(_join(prefix, rel))
    return out

def _py_library_impl(ctx, configured, state):
    dep_py = [t[PyInfo] for t in ctx.attr.deps if PyInfo in t]
    srcs = depset(ctx.files.srcs, transitive = [p.transitive_sources for p in dep_py])
    imports = depset(_py_imports(configured, ctx.attr.imports), transitive = [p.imports for p in dep_py])
    runfiles = ctx.runfiles(files = ctx.files.srcs, collect_default = True, collect_data = True)
    return [
        DefaultInfo(files = depset(ctx.files.srcs), runfiles = runfiles),
        PyInfo(transitive_sources = srcs, imports = imports, uses_shared_libraries = False, has_py2_only_sources = False, has_py3_only_sources = True),
    ]

def _py_executable_impl(ctx, configured, state):
    repo, package, name = _split_canonical(configured["label"])
    dep_py = [t[PyInfo] for t in ctx.attr.deps if PyInfo in t]
    srcs = depset(ctx.files.srcs, transitive = [p.transitive_sources for p in dep_py])
    imports = depset(_py_imports(configured, ctx.attr.imports), transitive = [p.imports for p in dep_py])
    main_file = ctx.file.main
    if main_file == None:
        if len(ctx.files.srcs) == 1:
            main_file = ctx.files.srcs[0]
        else:
            for f in ctx.files.srcs:
                if _basename(_file_data(f)["path"]) == name + ".py":
                    main_file = f
                    break
            if main_file == None and ctx.files.srcs:
                main_file = ctx.files.srcs[0]
    if main_file == None:
        _fail(str(ctx.label) + ": py_binary/py_test could not determine main Python file")
    exe = ctx.outputs.executable
    main_rloc = _runfiles_path(main_file)
    imp_list = _dedup(["_main"] + imports.to_list())
    py_exe = _cc_tool("python3")
    script_lines = [
        "#!" + py_exe,
        "import os, sys",
        "rf = os.environ.get('RUNFILES_DIR') or (os.path.abspath(__file__) + '.runfiles')",
        "extra = [" + ", ".join(["os.path.join(rf, " + repr(p) + ")" for p in imp_list]) + "]",
        "sys.path[:0] = [p for p in extra if os.path.isdir(p)]",
        "target = os.path.join(rf, " + repr(main_rloc) + ")",
        "if not os.path.exists(target):",
        "    target = " + repr(_file_data(main_file)["path"]),
        "os.environ['RUNFILES_DIR'] = rf",
        "os.execv(sys.executable, [sys.executable, target] + sys.argv[1:])",
        "",
    ]
    ctx.actions.write(output = exe, content = "\n".join(script_lines), is_executable = True)
    runfiles = ctx.runfiles(files = [exe] + ctx.files.srcs, transitive_files = srcs, collect_default = True, collect_data = True)
    providers = [
        DefaultInfo(files = depset([exe]), executable = exe, runfiles = runfiles),
        PyInfo(transitive_sources = srcs, imports = imports, uses_shared_libraries = False, has_py2_only_sources = False, has_py3_only_sources = True),
    ]
    env = {k: _expand_location_text(state, configured, v) for k, v in (getattr(ctx.attr, "env", None) or {}).items()}
    env_inherit = list(getattr(ctx.attr, "env_inherit", None) or [])
    if env or env_inherit:
        providers.append(RunEnvironmentInfo(environment = env, inherited_environment = env_inherit))
    return providers

# --- Go rules (go_library, go_binary, go_test) ------------------------------

def _go_collect(ctx, configured):
    srcs = list(ctx.files.srcs)
    dep_infos = [t[GoInfo] for t in ctx.attr.deps if GoInfo in t]
    importpath = getattr(ctx.attr, "importpath", "") or ""
    for emb in getattr(ctx.attr, "embed", []):
        if GoInfo in emb:
            info = emb[GoInfo]
            srcs.extend(info.srcs)
            dep_infos.extend(info.direct_deps)
            if not importpath and info.importpath:
                importpath = info.importpath
    if not importpath:
        repo, package, name = _split_canonical(configured["label"])
        importpath = _join(package, name) if package else name
    return (srcs, dep_infos, importpath)

def _go_compile_pkg(ctx, configured, state, go_srcs, dep_infos, importpath, archive_name, extra_args = []):
    config = configured["config"]
    archive = ctx.actions.declare_file(archive_name)
    importcfg = ctx.actions.declare_file(archive_name + ".importcfg")
    # Collect direct dep importpath -> archive mappings
    direct_archives = []
    cfg_lines = []
    seen_imp = {}
    for d in dep_infos:
        if d.archive != None and d.importpath not in seen_imp:
            seen_imp[d.importpath] = True
            cfg_lines.append("packagefile " + d.importpath + "=" + _file_data(d.archive)["path"])
            direct_archives.append(d.archive)
    ctx.actions.write(output = importcfg, content = "\n".join(cfg_lines) + ("\n" if cfg_lines else ""))
    go_tool = _cc_tool("go")
    # Invoke `go tool compile` using a tiny deterministic wrapper that appends
    # the host GOROOT stdlib importcfg entries alongside our exact dep mappings.
    go_compile_cmd = (
        "GOROOT=$(" + _shell_quote(go_tool) + " env GOROOT); "
        + "TMP_CFG=" + _shell_quote(_file_data(archive)["path"] + ".full.importcfg") + "; "
        + "cp " + _shell_quote(_file_data(importcfg)["path"]) + ' "$TMP_CFG"; '
        + _shell_quote(go_tool) + " list -export -f '{{if .Export}}packagefile {{.ImportPath}}={{.Export}}{{end}}' std" + ' >> "$TMP_CFG" 2>/dev/null || true; '
        + _shell_quote(go_tool) + " tool compile -p " + _shell_quote(importpath)
        + ' -importcfg "$TMP_CFG" -pack -o ' + _shell_quote(_file_data(archive)["path"])
        + (" " + " ".join([_shell_quote(a) for a in extra_args]) if extra_args else "")
        + " " + " ".join([_shell_quote(_file_data(f)["path"]) for f in go_srcs])
        + ' && rm -f "$TMP_CFG"'
    )
    _record_action(state, configured, config, {
        "mnemonic": "GoCompilePkg",
        "kind": "spawn",
        "arguments": ["/bin/bash", "-c", go_compile_cmd],
        "inputs": depset(list(go_srcs) + direct_archives + [importcfg]),
        "outputs": [archive],
        "env": {"PATH": _DEFAULT_PATH},
        "execution_info": {},
    })
    return archive

def _go_link_bin(ctx, configured, state, main_archive, transitive_deps, output_file, x_defs = {}):
    config = configured["config"]
    linkcfg = ctx.actions.declare_file(_basename(_file_data(output_file)["path"]) + ".link.importcfg")
    cfg_lines = []
    dep_archives = [main_archive]
    seen_imp = {}
    for d in transitive_deps:
        if d.archive != None and d.importpath not in seen_imp:
            seen_imp[d.importpath] = True
            cfg_lines.append("packagefile " + d.importpath + "=" + _file_data(d.archive)["path"])
            dep_archives.append(d.archive)
    ctx.actions.write(output = linkcfg, content = "\n".join(cfg_lines) + ("\n" if cfg_lines else ""))
    go_tool = _cc_tool("go")
    x_flags = []
    for k, v in x_defs.items():
        x_flags.extend(["-X", k + "=" + v])
    go_link_cmd = (
        "TMP_CFG=" + _shell_quote(_file_data(output_file)["path"] + ".full.linkcfg") + "; "
        + "cp " + _shell_quote(_file_data(linkcfg)["path"]) + ' "$TMP_CFG"; '
        + _shell_quote(go_tool) + " list -export -f '{{if .Export}}packagefile {{.ImportPath}}={{.Export}}{{end}}' std" + ' >> "$TMP_CFG" 2>/dev/null || true; '
        + _shell_quote(go_tool) + ' tool link -importcfg "$TMP_CFG" -o ' + _shell_quote(_file_data(output_file)["path"])
        + (" " + " ".join([_shell_quote(a) for a in x_flags]) if x_flags else "")
        + " " + _shell_quote(_file_data(main_archive)["path"])
        + ' && rm -f "$TMP_CFG"'
    )
    _record_action(state, configured, config, {
        "mnemonic": "GoLink",
        "kind": "spawn",
        "arguments": ["/bin/bash", "-c", go_link_cmd],
        "inputs": depset(dep_archives + [linkcfg]),
        "outputs": [output_file],
        "env": {"PATH": _DEFAULT_PATH},
        "execution_info": {},
    })

def _go_library_impl(ctx, configured, state):
    repo, package, name = _split_canonical(configured["label"])
    srcs, dep_infos, importpath = _go_collect(ctx, configured)
    go_srcs = [f for f in srcs if _file_data(f)["path"].endswith(".go")]
    archive = _go_compile_pkg(ctx, configured, state, go_srcs, dep_infos, importpath, name + ".a") if go_srcs else None
    trans = depset(dep_infos, transitive = [d.transitive_deps for d in dep_infos])
    info = GoInfo(
        importpath = importpath,
        archive = archive,
        srcs = go_srcs,
        direct_deps = dep_infos,
        transitive_deps = trans,
    )
    out = [archive] if archive != None else []
    return [DefaultInfo(files = depset(out), runfiles = ctx.runfiles(collect_data = True, collect_default = True)), info]

def _go_binary_impl(ctx, configured, state):
    repo, package, name = _split_canonical(configured["label"])
    srcs, dep_infos, importpath = _go_collect(ctx, configured)
    go_srcs = [f for f in srcs if _file_data(f)["path"].endswith(".go")]
    main_a = _go_compile_pkg(ctx, configured, state, go_srcs, dep_infos, "main", name + ".main.a")
    trans = depset(dep_infos, transitive = [d.transitive_deps for d in dep_infos])
    exe = ctx.outputs.executable
    _go_link_bin(ctx, configured, state, main_a, trans.to_list(), exe, x_defs = ctx.attr.x_defs)
    runfiles = ctx.runfiles(files = [exe], collect_data = True, collect_default = True)
    return [DefaultInfo(files = depset([exe]), executable = exe, runfiles = runfiles)]

def _go_test_impl(ctx, configured, state):
    repo, package, name = _split_canonical(configured["label"])
    srcs, dep_infos, importpath = _go_collect(ctx, configured)
    go_srcs = [f for f in srcs if _file_data(f)["path"].endswith(".go")]
    test_a = _go_compile_pkg(ctx, configured, state, go_srcs, dep_infos, importpath, name + ".test.a")
    trans_list = depset(dep_infos, transitive = [d.transitive_deps for d in dep_infos]).to_list()
    exe = ctx.outputs.executable
    config = configured["config"]
    # Generate a Go testmain that discovers exported Test* functions in go_srcs via `go`
    # and links against test_a + transitive deps.
    linkcfg = ctx.actions.declare_file(name + ".test.linkcfg")
    cfg_lines = ["packagefile " + importpath + "=" + _file_data(test_a)["path"]]
    dep_archives = [test_a]
    seen_imp = {importpath: True}
    for d in trans_list:
        if d.archive != None and d.importpath not in seen_imp:
            seen_imp[d.importpath] = True
            cfg_lines.append("packagefile " + d.importpath + "=" + _file_data(d.archive)["path"])
            dep_archives.append(d.archive)
    ctx.actions.write(output = linkcfg, content = "\n".join(cfg_lines) + "\n")
    go_tool = _cc_tool("go")
    py_tool = _cc_tool("python3")
    gen_and_link = (
        py_tool + " -c " + _shell_quote(
            "import re, sys\n"
            + "pkg = sys.argv[1]\n"
            + "out = sys.argv[2]\n"
            + "tests = []\n"
            + "for p in sys.argv[3:]:\n"
            + "    if p.endswith('_test.go'):\n"
            + "        txt = open(p).read()\n"
            + "        tests.extend(re.findall(r'^func\\s+(Test[A-Za-z0-9_]+)\\s*\\(\\s*[A-Za-z0-9_]+\\s+\\*testing\\.T\\s*\\)', txt, re.M))\n"
            + "with open(out, 'w') as f:\n"
            + '    f.write("package main\\nimport (\\"os\\"; \\"testing\\"; \\"testing/internal/testdeps\\"")\n'
            + '    if tests: f.write("; _test " + repr(pkg))\n'
            + '    f.write(")\\nvar tests = []testing.InternalTest{\\n")\n'
            + '    for t in tests: f.write("  {Name: \\"" + t + "\\", F: _test." + t + "},\\n")\n'
            + '    f.write("}\\nfunc main() { m := testing.MainStart(testdeps.TestDeps{}, tests, nil, nil, nil); os.Exit(m.Run()) }\\n")\n'
        ) + " " + _shell_quote(importpath) + " " + _shell_quote(_file_data(exe)["path"] + ".testmain.go")
        + " " + " ".join([_shell_quote(_file_data(f)["path"]) for f in go_srcs]) + "; "
        + "TMP_CFG=" + _shell_quote(_file_data(exe)["path"] + ".full.cfg") + "; "
        + "cp " + _shell_quote(_file_data(linkcfg)["path"]) + ' "$TMP_CFG"; '
        + _shell_quote(go_tool) + " list -export -f '{{if .Export}}packagefile {{.ImportPath}}={{.Export}}{{end}}' std testing testing/internal/testdeps" + ' >> "$TMP_CFG" 2>/dev/null || true; '
        + _shell_quote(go_tool) + ' tool compile -p main -importcfg "$TMP_CFG" -pack -o ' + _shell_quote(_file_data(exe)["path"] + ".testmain.a") + " " + _shell_quote(_file_data(exe)["path"] + ".testmain.go") + "; "
        + _shell_quote(go_tool) + ' tool link -importcfg "$TMP_CFG" -o ' + _shell_quote(_file_data(exe)["path"]) + " " + _shell_quote(_file_data(exe)["path"] + ".testmain.a")
        + ' && rm -f "$TMP_CFG" ' + _shell_quote(_file_data(exe)["path"] + ".testmain.go") + " " + _shell_quote(_file_data(exe)["path"] + ".testmain.a")
    )
    _record_action(state, configured, config, {
        "mnemonic": "GoTestLink",
        "kind": "spawn",
        "arguments": ["/bin/bash", "-c", gen_and_link],
        "inputs": depset(list(go_srcs) + dep_archives + [linkcfg]),
        "outputs": [exe],
        "env": {"PATH": _DEFAULT_PATH},
        "execution_info": {},
    })
    runfiles = ctx.runfiles(files = [exe], collect_data = True, collect_default = True)
    return [DefaultInfo(files = depset([exe]), executable = exe, runfiles = runfiles)]

# --- Rust rules (rust_library, rust_binary, rust_test, rust_proc_macro, cargo_build_script) ---

def _rust_crate_root(srcs, explicit_root, crate_type, target_name):
    if explicit_root != None:
        return explicit_root
    if len(srcs) == 1:
        return srcs[0]
    preferred = ["lib.rs", target_name + ".rs"] if crate_type in ["rlib", "proc-macro"] else ["main.rs", target_name + ".rs"]
    for pref in preferred:
        for f in srcs:
            p = _file_data(f)["path"]
            if p.endswith("/src/" + pref) or p == "src/" + pref:
                return f
    for pref in preferred:
        for f in srcs:
            if _basename(_file_data(f)["path"]) == pref:
                return f
    return srcs[0] if srcs else None

def _rust_manifest_dir(configured):
    repo, package, _ = _split_canonical(configured["label"])
    if repo:
        return _join("external/" + repo, package) if package else ("external/" + repo)
    return package if package else "."

def _rust_default_edition(edition):
    return edition or _CONFIG.get("rust_default_edition") or "2021"

def _rust_compile(ctx, configured, state, crate_type, srcs, crate_root, dep_targets, proc_macro_targets, output_file, crate_name, edition, rustc_flags, crate_features = [], rustc_env = {}, compile_data = [], aliases = {}, build_scripts = [], is_test = False, pkg_name = "", pkg_version = ""):
    config = configured["config"]
    mode = config["compilation_mode"]
    rustc = _cc_tool("rustc")
    py = _cc_tool("python3")
    meta_hash = _short_hash(configured["label"] + "|" + crate_type + "|" + ("test" if is_test else "normal"))
    argv = [
        rustc,
        "--crate-name=" + crate_name.replace("-", "_"),
        "--edition=" + _rust_default_edition(edition),
        "-C", "metadata=" + meta_hash,
    ]
    if is_test:
        argv.append("--test")
    else:
        argv.append("--crate-type=" + crate_type)
        if crate_type == "proc-macro":
            argv.extend(["--extern", "proc_macro"])
    if mode == "opt":
        argv.append("-Copt-level=3")
    elif mode == "dbg":
        argv.append("-Cdebuginfo=2")
    for feat in _dedup(crate_features or []):
        argv.extend(["--cfg", 'feature="' + feat + '"'])
    direct_inputs = list(srcs) + list(compile_data)
    # Build alias map from target label -> alias name
    alias_by_label = {}
    for k, v in (aliases or {}).items():
        alias_by_label[str(k.label) if hasattr(k, "label") else str(k)] = v.replace("-", "_")
    dep_crates = []
    seen_extern = {}
    all_dep_targets = list(dep_targets) + list(proc_macro_targets)
    for t in all_dep_targets:
        if CrateInfo in t:
            c = t[CrateInfo]
            dep_crates.append(c)
            if c.output != None:
                ext_name = alias_by_label.get(str(t.label), c.name)
                if ext_name not in seen_extern:
                    seen_extern[ext_name] = True
                    argv.extend(["--extern", ext_name + "=" + _file_data(c.output)["path"]])
                direct_inputs.append(c.output)
    trans_crates = depset(dep_crates, transitive = [d.transitive_crates for d in dep_crates]).to_list()
    dep_dirs = {}
    for d in trans_crates:
        if d.output != None:
            direct_inputs.append(d.output)
            dep_dirs[_dirname(_file_data(d.output)["path"])] = True
    for ddir in sorted(dep_dirs.keys()):
        if ddir:
            argv.extend(["-L", "dependency=" + ddir])
    for flag in (rustc_flags or []):
        argv.append(_expand_location_text(state, configured, flag))
    # A linked crate links the C libraries its crate graph depends on, as
    # rules_rust does; an rlib only records them for its consumers.
    if is_test or crate_type in ("bin", "cdylib", "dylib", "staticlib"):
        cc_targets = list(dep_targets)
        for d in trans_crates:
            cc_targets.extend(getattr(d, "dep_targets", None) or [])
        linking_contexts = [t[CcInfo].linking_context for t in cc_targets if CcInfo in t]
        if linking_contexts:
            for li in _cc_merge_linking_contexts(linking_contexts).linker_inputs.to_list():
                for lib in li.libraries:
                    arc = lib.pic_static_library or lib.static_library or lib.dynamic_library or lib.interface_library
                    if arc != None:
                        direct_inputs.append(arc)
                        argv.extend(["-C", "link-arg=" + _file_data(arc)["path"]])
                for f in li.user_link_flags:
                    argv.extend(["-C", "link-arg=" + f])
                direct_inputs.extend(li.additional_inputs)
    # Cap-lints allow for external crates (matches Cargo / rules_rust)
    repo, _, _ = _split_canonical(configured["label"])
    if repo:
        argv.extend(["--cap-lints", "allow"])
    argv.extend(["-o", _file_data(output_file)["path"], _file_data(crate_root)["path"]])
    env = {
        "PATH": _DEFAULT_PATH,
        "CARGO_CRATE_NAME": crate_name.replace("-", "_"),
        "CARGO_PKG_NAME": pkg_name or crate_name,
        "CARGO_PKG_VERSION": pkg_version or "0.0.0",
        "CARGO_MANIFEST_DIR": _rust_manifest_dir(configured),
    }
    if pkg_version:
        vparts = pkg_version.split("-")[0].split(".")
        env["CARGO_PKG_VERSION_MAJOR"] = vparts[0] if len(vparts) > 0 else "0"
        env["CARGO_PKG_VERSION_MINOR"] = vparts[1] if len(vparts) > 1 else "0"
        env["CARGO_PKG_VERSION_PATCH"] = vparts[2] if len(vparts) > 2 else "0"
    for feat in _dedup(crate_features or []):
        env["CARGO_FEATURE_" + feat.upper().replace("-", "_")] = "1"
    for k, v in (rustc_env or {}).items():
        env[k] = _expand_location_text(state, configured, v)
    # If any cargo_build_script deps exist, wrap rustc with a tiny launcher that applies
    # OUT_DIR + cargo:rustc-cfg / cargo:rustc-env / cargo:rustc-link-* directives.
    bs_files = []
    for bs in (build_scripts or []):
        if bs.flags_file != None:
            bs_files.append(_file_data(bs.flags_file)["path"])
            direct_inputs.append(bs.flags_file)
        if bs.out_dir_marker != None:
            direct_inputs.append(bs.out_dir_marker)
    final_argv = argv
    if bs_files:
        wrapper_py = (
            "import json, os, shlex, sys\n"
            + "meta_files = json.loads(sys.argv[1])\n"
            + "cmd = list(sys.argv[2:])\n"
            + "env = dict(os.environ)\n"
            + "env['CARGO_MANIFEST_DIR'] = os.path.abspath(env.get('CARGO_MANIFEST_DIR', '.'))\n"
            + "for mf in meta_files:\n"
            + "    d = json.load(open(mf, encoding='utf-8'))\n"
            + "    if d.get('out_dir'):\n"
            + "        env['OUT_DIR'] = os.path.abspath(d['out_dir'])\n"
            + "    for k, v in d.get('env', {}).items():\n"
            + "        env[k] = v\n"
            + "    for c in d.get('cfgs', []):\n"
            + "        cmd.extend(['--cfg', c])\n"
            + "    for s in d.get('link_search', []):\n"
            + "        cmd.extend(['-L', s])\n"
            + "    for l in d.get('link_libs', []):\n"
            + "        cmd.extend(['-l', l])\n"
            + "    for f in d.get('flags', []):\n"
            + "        cmd.extend(shlex.split(f))\n"
            + "os.execve(cmd[0], cmd, env)\n"
        )
        final_argv = [py, "-c", wrapper_py, json.encode(bs_files)] + argv
    _record_action(state, configured, config, {
        "mnemonic": "Rustc",
        "kind": "spawn",
        "arguments": final_argv,
        "inputs": depset(direct_inputs),
        "outputs": [output_file],
        "env": env,
        "execution_info": {},
    })

def _cargo_build_script_impl(ctx, configured, state):
    repo, package, name = _split_canonical(configured["label"])
    config = configured["config"]
    srcs = ctx.files.srcs
    root = _rust_crate_root(srcs, ctx.file.crate_root, "bin", "build")
    if root == None:
        _fail(str(ctx.label) + ": cargo_build_script requires build.rs in srcs")
    crate_name = (ctx.attr.crate_name or name).replace("-", "_")
    bs_bin = ctx.actions.declare_file(name + "_bin")
    _rust_compile(
        ctx, configured, state, "bin", srcs, root,
        ctx.attr.deps, ctx.attr.proc_macro_deps, bs_bin,
        crate_name, _rust_default_edition(ctx.attr.edition), ctx.attr.rustc_flags,
        crate_features = ctx.attr.crate_features,
        rustc_env = ctx.attr.rustc_env,
        compile_data = ctx.files.compile_data,
        aliases = ctx.attr.aliases,
        pkg_name = ctx.attr.pkg_name or crate_name,
        pkg_version = ctx.attr.version or "0.0.0",
    )
    out_dir = ctx.actions.declare_directory(name + ".out_dir")
    flags_file = ctx.actions.declare_file(name + ".build_script.json")
    out_dir_rel = _file_data(out_dir)["path"]
    py = _cc_tool("python3")
    rustc = _cc_tool("rustc")
    arch = _CONFIG.get("arch", "x86_64")
    os_name = _CONFIG.get("os", "linux")
    target_triple = (
        ("aarch64" if arch == "arm64" else arch)
        + ("-apple-darwin" if os_name == "macos" else "-unknown-linux-gnu")
    )
    runner_py = (
        "import json, os, subprocess, sys\n"
        + "bs_bin, out_dir, flags_out = sys.argv[1:4]\n"
        + "os.makedirs(out_dir, exist_ok=True)\n"
        + "env = dict(os.environ)\n"
        + "env['OUT_DIR'] = os.path.abspath(out_dir)\n"
        + "env['CARGO_MANIFEST_DIR'] = os.path.abspath(env.get('CARGO_MANIFEST_DIR', '.'))\n"
        + "proc = subprocess.run([os.path.abspath(bs_bin)], cwd=env['CARGO_MANIFEST_DIR'], env=env, capture_output=True, text=True)\n"
        + "if proc.returncode != 0:\n"
        + "    sys.stderr.write(proc.stdout + proc.stderr)\n"
        + "    sys.exit(proc.returncode)\n"
        + "cfgs, link_search, link_libs, flags = [], [], [], []\n"
        + "extra_env = {}\n"
        + "for line in proc.stdout.splitlines():\n"
        + "    if line.startswith('cargo::'):\n"
        + "        body = line[7:]\n"
        + "    elif line.startswith('cargo:'):\n"
        + "        body = line[6:]\n"
        + "    else:\n"
        + "        continue\n"
        + "    if body.startswith('rustc-cfg='):\n"
        + "        cfgs.append(body[10:])\n"
        + "    elif body.startswith('rustc-env='):\n"
        + "        k, _, v = body[10:].partition('=')\n"
        + "        if k:\n"
        + "            extra_env[k] = v\n"
        + "    elif body.startswith('rustc-link-search='):\n"
        + "        link_search.append(body[18:])\n"
        + "    elif body.startswith('rustc-link-lib='):\n"
        + "        link_libs.append(body[15:])\n"
        + "    elif body.startswith('rustc-flags='):\n"
        + "        flags.append(body[12:])\n"
        + "with open(flags_out, 'w', encoding='utf-8') as f:\n"
        + "    json.dump({'out_dir': out_dir, 'cfgs': cfgs, 'env': extra_env, 'link_search': link_search, 'link_libs': link_libs, 'flags': flags}, f, sort_keys=True)\n"
    )
    bs_env = {
        "PATH": _DEFAULT_PATH,
        "RUSTC": rustc,
        "TARGET": target_triple,
        "HOST": target_triple,
        "OPT_LEVEL": "3" if config["compilation_mode"] == "opt" else "0",
        "DEBUG": "false" if config["compilation_mode"] == "opt" else "true",
        "PROFILE": "release" if config["compilation_mode"] == "opt" else "debug",
        "NUM_JOBS": "1",
        "CARGO_CFG_TARGET_ARCH": "aarch64" if arch == "arm64" else arch,
        "CARGO_CFG_TARGET_OS": "macos" if os_name == "macos" else "linux",
        "CARGO_CFG_TARGET_FAMILY": "unix",
        "CARGO_CFG_TARGET_ENV": "gnu" if os_name == "linux" else "",
        "CARGO_CFG_TARGET_ENDIAN": "little",
        "CARGO_CFG_TARGET_POINTER_WIDTH": "64",
        "CARGO_CFG_UNIX": "",
        "CARGO_PKG_NAME": ctx.attr.pkg_name or crate_name,
        "CARGO_PKG_VERSION": ctx.attr.version or "0.0.0",
        "CARGO_MANIFEST_DIR": _rust_manifest_dir(configured),
    }
    if ctx.attr.version:
        vp = ctx.attr.version.split("-")[0].split(".")
        bs_env["CARGO_PKG_VERSION_MAJOR"] = vp[0] if len(vp) > 0 else "0"
        bs_env["CARGO_PKG_VERSION_MINOR"] = vp[1] if len(vp) > 1 else "0"
        bs_env["CARGO_PKG_VERSION_PATCH"] = vp[2] if len(vp) > 2 else "0"
    for feat in _dedup(ctx.attr.crate_features or []):
        bs_env["CARGO_FEATURE_" + feat.upper().replace("-", "_")] = "1"
    for k, v in (ctx.attr.build_script_env or {}).items():
        bs_env[k] = _expand_location_text(state, configured, v)
    _record_action(state, configured, config, {
        "mnemonic": "CargoBuildScriptRun",
        "kind": "spawn",
        "arguments": [py, "-c", runner_py, _file_data(bs_bin)["path"], out_dir_rel, _file_data(flags_file)["path"]],
        "inputs": depset([bs_bin] + list(ctx.files.data) + list(ctx.files.build_script_data)),
        "outputs": [flags_file, out_dir],
        "env": bs_env,
        "execution_info": {},
    })
    info = BuildScriptInfo(flags_file = flags_file, out_dir_marker = out_dir)
    return [DefaultInfo(files = depset([flags_file, out_dir])), info]

def _rust_library_impl(ctx, configured, state, crate_type = "rlib"):
    repo, package, name = _split_canonical(configured["label"])
    crate_name = (ctx.attr.crate_name or name).replace("-", "_")
    srcs = ctx.files.srcs
    root = _rust_crate_root(srcs, ctx.file.crate_root, crate_type, name)
    if root == None:
        _fail(str(ctx.label) + ": rust_library requires at least one .rs source file")
    dep_crates = [t[CrateInfo] for t in ctx.attr.deps if CrateInfo in t]
    proc_macros = [t[CrateInfo] for t in ctx.attr.proc_macro_deps if CrateInfo in t]
    build_scripts = [t[BuildScriptInfo] for t in ctx.attr.deps if BuildScriptInfo in t]
    ext = ".so" if crate_type == "proc-macro" else ".rlib"
    meta_hash = _short_hash(configured["label"] + "|" + crate_type)
    out = ctx.actions.declare_file("lib" + crate_name + "-" + meta_hash + ext)
    _rust_compile(
        ctx, configured, state, crate_type, srcs, root,
        ctx.attr.deps, ctx.attr.proc_macro_deps, out,
        crate_name, ctx.attr.edition, ctx.attr.rustc_flags,
        crate_features = ctx.attr.crate_features,
        rustc_env = ctx.attr.rustc_env,
        compile_data = ctx.files.compile_data,
        aliases = ctx.attr.aliases,
        build_scripts = build_scripts,
        pkg_name = ctx.attr.pkg_name or crate_name,
        pkg_version = ctx.attr.version or "0.0.0",
    )
    trans = depset(dep_crates + proc_macros, transitive = [d.transitive_crates for d in dep_crates + proc_macros])
    info = CrateInfo(
        name = crate_name,
        type = crate_type,
        root = root,
        srcs = depset(srcs),
        deps = depset(dep_crates),
        dep_targets = list(ctx.attr.deps),
        proc_macro_deps = depset(proc_macros),
        proc_macro_targets = list(ctx.attr.proc_macro_deps),
        output = out,
        edition = _rust_default_edition(ctx.attr.edition),
        rustc_flags = list(ctx.attr.rustc_flags),
        crate_features = list(ctx.attr.crate_features),
        rustc_env = dict(ctx.attr.rustc_env),
        compile_data = list(ctx.files.compile_data),
        aliases = dict(ctx.attr.aliases),
        build_scripts = build_scripts,
        pkg_name = ctx.attr.pkg_name or crate_name,
        pkg_version = ctx.attr.version or "0.0.0",
        transitive_crates = trans,
    )
    return [DefaultInfo(files = depset([out]), runfiles = ctx.runfiles(collect_data = True, collect_default = True)), info]

def _rust_proc_macro_impl(ctx, configured, state):
    return _rust_library_impl(ctx, configured, state, crate_type = "proc-macro")

def _rust_binary_impl(ctx, configured, state):
    repo, package, name = _split_canonical(configured["label"])
    crate_name = (ctx.attr.crate_name or name).replace("-", "_")
    srcs = ctx.files.srcs
    root = _rust_crate_root(srcs, ctx.file.crate_root, "bin", name)
    if root == None:
        _fail(str(ctx.label) + ": rust_binary requires at least one .rs source file")
    build_scripts = [t[BuildScriptInfo] for t in ctx.attr.deps if BuildScriptInfo in t]
    exe = ctx.outputs.executable
    _rust_compile(
        ctx, configured, state, "bin", srcs, root,
        ctx.attr.deps, ctx.attr.proc_macro_deps, exe,
        crate_name, ctx.attr.edition, ctx.attr.rustc_flags,
        crate_features = ctx.attr.crate_features,
        rustc_env = ctx.attr.rustc_env,
        compile_data = ctx.files.compile_data,
        aliases = ctx.attr.aliases,
        build_scripts = build_scripts,
        pkg_name = ctx.attr.pkg_name or crate_name,
        pkg_version = ctx.attr.version or "0.0.0",
    )
    dep_crates = [t[CrateInfo] for t in ctx.attr.deps if CrateInfo in t]
    proc_macros = [t[CrateInfo] for t in ctx.attr.proc_macro_deps if CrateInfo in t]
    trans = depset(dep_crates + proc_macros, transitive = [d.transitive_crates for d in dep_crates + proc_macros])
    info = CrateInfo(
        name = crate_name,
        type = "bin",
        root = root,
        srcs = depset(srcs),
        deps = depset(dep_crates),
        dep_targets = list(ctx.attr.deps),
        proc_macro_deps = depset(proc_macros),
        proc_macro_targets = list(ctx.attr.proc_macro_deps),
        output = exe,
        edition = _rust_default_edition(ctx.attr.edition),
        rustc_flags = list(ctx.attr.rustc_flags),
        crate_features = list(ctx.attr.crate_features),
        rustc_env = dict(ctx.attr.rustc_env),
        compile_data = list(ctx.files.compile_data),
        aliases = dict(ctx.attr.aliases),
        build_scripts = build_scripts,
        pkg_name = ctx.attr.pkg_name or crate_name,
        pkg_version = ctx.attr.version or "0.0.0",
        transitive_crates = trans,
    )
    runfiles = ctx.runfiles(files = [exe], collect_data = True, collect_default = True)
    providers = [DefaultInfo(files = depset([exe]), executable = exe, runfiles = runfiles), info]
    env = {k: _expand_location_text(state, configured, v) for k, v in (getattr(ctx.attr, "env", None) or {}).items()}
    env_inherit = list(getattr(ctx.attr, "env_inherit", None) or [])
    if env or env_inherit:
        providers.append(RunEnvironmentInfo(environment = env, inherited_environment = env_inherit))
    return providers

def _rust_test_impl(ctx, configured, state):
    repo, package, name = _split_canonical(configured["label"])
    crate_target = ctx.attr.crate
    dep_targets = list(ctx.attr.deps)
    proc_macro_targets = list(ctx.attr.proc_macro_deps)
    build_scripts = [t[BuildScriptInfo] for t in ctx.attr.deps if BuildScriptInfo in t]
    crate_features = list(ctx.attr.crate_features)
    rustc_env = dict(ctx.attr.rustc_env)
    compile_data = list(ctx.files.compile_data)
    aliases = dict(ctx.attr.aliases)
    pkg_name = ctx.attr.pkg_name or ""
    pkg_version = ctx.attr.version or ""
    if crate_target != None and CrateInfo in crate_target:
        cinfo = crate_target[CrateInfo]
        srcs = cinfo.srcs.to_list() + ctx.files.srcs
        root = cinfo.root
        crate_name = cinfo.name
        edition = ctx.attr.edition or cinfo.edition
        dep_targets = list(cinfo.dep_targets) + dep_targets
        proc_macro_targets = list(cinfo.proc_macro_targets) + proc_macro_targets
        rustc_flags = list(cinfo.rustc_flags) + list(ctx.attr.rustc_flags)
        crate_features = list(cinfo.crate_features) + crate_features
        merged_env = dict(cinfo.rustc_env)
        merged_env.update(rustc_env)
        rustc_env = merged_env
        compile_data = list(cinfo.compile_data) + compile_data
        merged_aliases = dict(cinfo.aliases)
        merged_aliases.update(aliases)
        aliases = merged_aliases
        build_scripts = list(cinfo.build_scripts) + build_scripts
        if not pkg_name:
            pkg_name = cinfo.pkg_name
        if not pkg_version:
            pkg_version = cinfo.pkg_version
    else:
        srcs = ctx.files.srcs
        root = _rust_crate_root(srcs, ctx.file.crate_root, "bin", name)
        crate_name = (ctx.attr.crate_name or name).replace("-", "_")
        edition = _rust_default_edition(ctx.attr.edition)
        rustc_flags = list(ctx.attr.rustc_flags)
    if root == None:
        _fail(str(ctx.label) + ": rust_test requires either 'crate' or 'srcs'")
    exe = ctx.outputs.executable
    _rust_compile(
        ctx, configured, state, "bin", srcs, root,
        dep_targets, proc_macro_targets, exe,
        crate_name, edition, rustc_flags,
        crate_features = crate_features,
        rustc_env = rustc_env,
        compile_data = compile_data,
        aliases = aliases,
        build_scripts = build_scripts,
        is_test = True,
        pkg_name = pkg_name or crate_name,
        pkg_version = pkg_version or "0.0.0",
    )
    runfiles = ctx.runfiles(files = [exe], collect_data = True, collect_default = True)
    providers = [DefaultInfo(files = depset([exe]), executable = exe, runfiles = runfiles)]
    env = {k: _expand_location_text(state, configured, v) for k, v in (getattr(ctx.attr, "env", None) or {}).items()}
    env_inherit = list(getattr(ctx.attr, "env_inherit", None) or [])
    if env or env_inherit:
        providers.append(RunEnvironmentInfo(environment = env, inherited_environment = env_inherit))
    return providers

_CC_COMMON_ATTRS = {
    "srcs": attr.label_list(allow_files = True),
    "deps": attr.label_list(),
    "data": attr.label_list(allow_files = True),
    "copts": attr.string_list(),
    "conlyopts": attr.string_list(),
    "cxxopts": attr.string_list(),
    "linkopts": attr.string_list(),
    "defines": attr.string_list(),
    "local_defines": attr.string_list(),
    "includes": attr.string_list(),
    "linkstatic": attr.bool(default = True),
    "additional_linker_inputs": attr.label_list(allow_files = True),
    "nocopts": attr.string(),
    "stamp": attr.int(default = -1),
}

_CC_LIBRARY_ATTRS = dict(_CC_COMMON_ATTRS)
_CC_LIBRARY_ATTRS.update({
    "hdrs": attr.label_list(allow_files = True),
    "textual_hdrs": attr.label_list(allow_files = True),
    "implementation_deps": attr.label_list(),
    "alwayslink": attr.bool(),
    "include_prefix": attr.string(),
    "strip_include_prefix": attr.string(),
    "hdrs_check": attr.string(),
    "win_def_file": attr.label(allow_single_file = True),
})

_CC_BINARY_ATTRS = dict(_CC_COMMON_ATTRS)
_CC_BINARY_ATTRS.update({
    "linkshared": attr.bool(),
    "malloc": attr.label(),
    "dynamic_deps": attr.label_list(),
    "reexport_deps": attr.label_list(),
})

_PY_ATTRS = {
    "srcs": attr.label_list(allow_files = True),
    "deps": attr.label_list(),
    "data": attr.label_list(allow_files = True),
    "imports": attr.string_list(),
    "srcs_version": attr.string(),
    "python_version": attr.string(),
    "main": attr.label(allow_single_file = True),
    "legacy_create_init": attr.int(default = -1),
    "stamp": attr.int(default = -1),
}

_GO_ATTRS = {
    "srcs": attr.label_list(allow_files = True),
    "deps": attr.label_list(),
    "embed": attr.label_list(),
    "embedsrcs": attr.label_list(allow_files = True),
    "data": attr.label_list(allow_files = True),
    "importpath": attr.string(),
    "importmap": attr.string(),
    "gc_goopts": attr.string_list(),
    "gotags": attr.string_list(),
    "x_defs": attr.string_dict(),
    "cgo": attr.bool(),
    "copts": attr.string_list(),
    "clinkopts": attr.string_list(),
    "pure": attr.string(),
    "static": attr.string(),
    "goos": attr.string(),
    "goarch": attr.string(),
    "out": attr.string(),
    "rundir": attr.string(),
}

_RUST_ATTRS = {
    "srcs": attr.label_list(allow_files = True),
    "crate_root": attr.label(allow_single_file = True),
    "crate_name": attr.string(),
    "crate": attr.label(),
    "crate_type": attr.string(),
    "deps": attr.label_list(),
    "proc_macro_deps": attr.label_list(cfg = "exec"),
    "data": attr.label_list(allow_files = True),
    "compile_data": attr.label_list(allow_files = True),
    "edition": attr.string(default = ""),
    "rustc_flags": attr.string_list(),
    "rustc_env": attr.string_dict(),
    "rustc_env_files": attr.label_list(allow_files = True),
    "aliases": attr.label_keyed_string_dict(),
    "crate_features": attr.string_list(),
    "version": attr.string(),
    "pkg_name": attr.string(),
    "build_script_env": attr.string_dict(),
    "build_script_data": attr.label_list(allow_files = True),
    "rundir": attr.string(),
    "linker_script": attr.label(allow_single_file = True),
    "stamp": attr.int(default = -1),
    "use_libtest_harness": attr.bool(default = True),
    "links": attr.string(),
    "tools": attr.label_list(allow_files = True, cfg = "exec"),
}

# --- Protobuf rules ---------------------------------------------------------

def _ident_sanitize(s):
    out = []
    for ch in s.elems():
        if (ch >= "a" and ch <= "z") or (ch >= "A" and ch <= "Z") or (ch >= "0" and ch <= "9") or ch == "_":
            out.append(ch)
        else:
            out.append("_")
    res = "".join(out)
    return res if res else "mod"

def _proto_source_root_of(ctx, srcs):
    strip = getattr(ctx.attr, "strip_import_prefix", "") or ""
    if strip:
        if strip.startswith("/"):
            return strip.lstrip("/")
        return _join(ctx.label.package, strip)
    if srcs:
        r = srcs[0].root.path
        if r:
            return r
    return "."

def _proto_library_impl(ctx, configured, state):
    srcs = list(ctx.files.srcs)
    dep_protos = [t[ProtoInfo] for t in ctx.attr.deps if ProtoInfo in t]
    exp_protos = [t[ProtoInfo] for t in getattr(ctx.attr, "exports", []) if ProtoInfo in t]
    all_dep_protos = dep_protos + exp_protos
    proto_root = _proto_source_root_of(ctx, srcs)
    trans_srcs = depset(srcs, transitive = [p.transitive_sources for p in all_dep_protos])
    trans_imports = depset([proto_root], transitive = [p.transitive_imports for p in all_dep_protos])
    desc = ctx.actions.declare_file(ctx.label.name + "-descriptor-set.proto.bin")
    protoc = _cc_tool("protoc") or "protoc"
    if srcs:
        args = []
        for imp in _dedup(trans_imports.to_list()):
            args.append("-I" + (imp or "."))
        args.extend(["--include_imports", "--descriptor_set_out=" + desc.path])
        for f in srcs:
            args.append(f.path)
        ctx.actions.run(
            executable = protoc,
            arguments = args,
            inputs = trans_srcs,
            outputs = [desc],
            mnemonic = "GenProtoDescriptorSet",
            progress_message = "Generating Descriptor Set proto_library " + str(ctx.label),
        )
    else:
        ctx.actions.write(output = desc, content = "")
    trans_descs = depset([desc], transitive = [p.transitive_descriptor_sets for p in all_dep_protos])
    info = ProtoInfo(
        direct_sources = srcs,
        transitive_sources = trans_srcs,
        transitive_imports = trans_imports,
        direct_descriptor_set = desc,
        transitive_descriptor_sets = trans_descs,
        proto_source_root = proto_root,
        check_deps_sources = depset(srcs),
    )
    return [DefaultInfo(files = depset([desc])), info]

def _proto_strip_ext(path):
    return path[:-6] if path.endswith(".proto") else path

def _cc_proto_library_impl(ctx, configured, state):
    dep_protos = [t[ProtoInfo] for t in ctx.attr.deps if ProtoInfo in t]
    protoc = _cc_tool("protoc") or "protoc"
    gen_hdrs = []
    gen_srcs = []
    trans_srcs = depset([], transitive = [p.transitive_sources for p in dep_protos])
    trans_imports = _dedup(depset([], transitive = [p.transitive_imports for p in dep_protos]).to_list())
    gen_root = ctx.bin_dir.path
    direct_protos = []
    for p in dep_protos:
        for f in p.direct_sources:
            direct_protos.append(f)
            stem = _proto_strip_ext(f.basename)
            gen_hdrs.append(ctx.actions.declare_file(stem + ".pb.h"))
            gen_srcs.append(ctx.actions.declare_file(stem + ".pb.cc"))
    if direct_protos:
        args = ["-I" + (imp or ".") for imp in (trans_imports or ["."])]
        args.append("--cpp_out=" + gen_root)
        for f in direct_protos:
            args.append(f.path)
        ctx.actions.run(
            executable = protoc,
            arguments = args,
            inputs = trans_srcs,
            outputs = gen_hdrs + gen_srcs,
            mnemonic = "GenProto",
            progress_message = "Generating C++ proto_library " + str(ctx.label),
        )
    dep_cc = [t[CcInfo] for t in ctx.attr.deps if CcInfo in t]
    inc_dirs = [gen_root] + ([_join(gen_root, ctx.label.package)] if ctx.label.package else [])
    own_comp = _cc_create_compilation_context(
        headers = gen_hdrs,
        includes = inc_dirs,
        quote_includes = inc_dirs,
        direct_public_headers = gen_hdrs,
    )
    comp = _cc_merge_compilation_contexts([own_comp] + [c.compilation_context for c in dep_cc])
    objs = _cc_compile_sources(ctx, configured, state, gen_srcs, comp, [], [], [], [])
    libs = []
    if objs:
        archive = _cc_archive_objects(ctx, configured, state, objs, ctx.label.name)
        libs.append(_cc_create_library_to_link(static_library = archive))
    li = _cc_create_linker_input(owner = ctx.label, libraries = libs, user_link_flags = ["-lprotobuf"])
    linking = _cc_merge_linking_contexts([_cc_create_linking_context([li])] + [c.linking_context for c in dep_cc])
    out_files = gen_hdrs + gen_srcs + [l.static_library for l in libs if l.static_library != None]
    return [DefaultInfo(files = depset(out_files)), CcInfo(compilation_context = comp, linking_context = linking)]

def _py_proto_library_impl(ctx, configured, state):
    dep_protos = [t[ProtoInfo] for t in ctx.attr.deps if ProtoInfo in t]
    protoc = _cc_tool("protoc") or "protoc"
    trans_srcs = depset([], transitive = [p.transitive_sources for p in dep_protos])
    trans_imports = _dedup(depset([], transitive = [p.transitive_imports for p in dep_protos]).to_list())
    gen_root = ctx.bin_dir.path
    gen_py = []
    direct_protos = []
    for p in dep_protos:
        for f in p.direct_sources:
            direct_protos.append(f)
            gen_py.append(ctx.actions.declare_file(_proto_strip_ext(f.basename) + "_pb2.py"))
    if direct_protos:
        args = ["-I" + (imp or ".") for imp in (trans_imports or ["."])]
        args.append("--python_out=" + gen_root)
        for f in direct_protos:
            args.append(f.path)
        ctx.actions.run(
            executable = protoc,
            arguments = args,
            inputs = trans_srcs,
            outputs = gen_py,
            mnemonic = "GenPyProto",
            progress_message = "Generating Python proto_library " + str(ctx.label),
        )
    dep_py = [t[PyInfo] for t in ctx.attr.deps if PyInfo in t]
    py_srcs = depset(gen_py, transitive = [p.transitive_sources for p in dep_py])
    py_imps = depset([gen_root], transitive = [p.imports for p in dep_py])
    return [
        DefaultInfo(files = depset(gen_py)),
        PyInfo(transitive_sources = py_srcs, imports = py_imps, uses_shared_libraries = False, has_py2_only_sources = False, has_py3_only_sources = True),
    ]

def _java_proto_library_impl(ctx, configured, state):
    dep_protos = [t[ProtoInfo] for t in ctx.attr.deps if ProtoInfo in t]
    protoc = _cc_tool("protoc") or "protoc"
    trans_srcs = depset([], transitive = [p.transitive_sources for p in dep_protos])
    trans_imports = _dedup(depset([], transitive = [p.transitive_imports for p in dep_protos]).to_list())
    srcjar = ctx.actions.declare_file("lib" + ctx.label.name + "-src.jar")
    direct_protos = [f for p in dep_protos for f in p.direct_sources]
    if direct_protos:
        args = ["-I" + (imp or ".") for imp in (trans_imports or ["."])]
        args.append("--java_out=" + srcjar.path)
        for f in direct_protos:
            args.append(f.path)
        ctx.actions.run(
            executable = protoc,
            arguments = args,
            inputs = trans_srcs,
            outputs = [srcjar],
            mnemonic = "GenJavaProto",
            progress_message = "Generating Java proto_library " + str(ctx.label),
        )
    else:
        ctx.actions.write(output = srcjar, content = "")
    dep_java = [t[JavaInfo] for t in ctx.attr.deps if JavaInfo in t]
    info = _java_merge_info([srcjar], dep_java, [], [], [srcjar])
    return [DefaultInfo(files = depset([srcjar])), info]

def _rust_proto_library_impl(ctx, configured, state):
    dep_protos = [t[ProtoInfo] for t in ctx.attr.deps if ProtoInfo in t]
    protoc = _cc_tool("protoc") or "protoc"
    trans_srcs = depset([], transitive = [p.transitive_sources for p in dep_protos])
    trans_imports = _dedup(depset([], transitive = [p.transitive_imports for p in dep_protos]).to_list())
    gen_root = ctx.bin_dir.path
    gen_rs = []
    direct_protos = []
    for p in dep_protos:
        for f in p.direct_sources:
            direct_protos.append(f)
            gen_rs.append(ctx.actions.declare_file(_proto_strip_ext(f.basename) + ".rs"))
    if direct_protos:
        args = ["-I" + (imp or ".") for imp in (trans_imports or ["."])]
        args.append("--rust_out=" + gen_root)
        for f in direct_protos:
            args.append(f.path)
        ctx.actions.run(
            executable = protoc,
            arguments = args,
            inputs = trans_srcs,
            outputs = gen_rs,
            mnemonic = "GenRustProto",
            progress_message = "Generating Rust proto_library " + str(ctx.label),
        )
    crate_name = _ident_sanitize(ctx.label.name)
    out = gen_rs[0] if gen_rs else ctx.actions.declare_file("lib" + crate_name + ".rlib")
    if not gen_rs:
        ctx.actions.write(output = out, content = "")
    info = CrateInfo(
        name = crate_name,
        type = "rlib",
        root = out,
        srcs = depset(gen_rs),
        deps = depset([]),
        proc_macro_deps = depset([]),
        aliases = {},
        output = out,
        edition = "2021",
        rustc_env = {},
        compile_data = depset([]),
        is_test = False,
        transitive_crates = depset([]),
    )
    return [DefaultInfo(files = depset(gen_rs or [out])), info]

# --- Java rules -------------------------------------------------------------

def _java_merge_info(own_jars, dep_infos, runtime_dep_infos, export_infos, srcjars = [], plugins = []):
    compile_direct = list(own_jars)
    for e in export_infos:
        compile_direct.extend(e.compile_jars.to_list())
    trans_compile = depset(
        compile_direct,
        transitive = [d.transitive_compile_time_jars for d in dep_infos + export_infos],
    )
    trans_runtime = depset(
        own_jars,
        transitive = [d.transitive_runtime_jars for d in dep_infos + runtime_dep_infos + export_infos],
    )
    return JavaInfo(
        compile_jars = depset(compile_direct),
        full_compile_jars = depset(compile_direct),
        transitive_compile_time_jars = trans_compile,
        transitive_runtime_jars = trans_runtime,
        runtime_output_jars = list(own_jars),
        source_jars = list(srcjars),
        java_outputs = [struct(class_jar = j, compile_jar = j) for j in own_jars],
        plugins = depset(plugins, transitive = [d.plugins for d in dep_infos + export_infos]),
    )

def _java_compile_jar(ctx, jar_name, srcs, resources, dep_infos, javacopts, plugins):
    out_jar = ctx.actions.declare_file(jar_name)
    java_srcs = [f for f in srcs if f.path.endswith(".java")]
    cp_jars = _dedup(depset([], transitive = [d.transitive_compile_time_jars for d in dep_infos]).to_list())
    py = _cc_tool("python3") or "/usr/bin/python3"
    javac = _cc_tool("javac") or "javac"
    jar_bin = _cc_tool("jar") or "jar"
    pkg_prefix = (ctx.label.package + "/") if ctx.label.package else ""
    driver = (
        "import os, shutil, subprocess, sys, tempfile, zipfile\n"
        + "javac, jar_bin, out_jar, cp, pkg_prefix = sys.argv[1:6]\n"
        + "idx = sys.argv.index('--srcs')\n"
        + "ridx = sys.argv.index('--res')\n"
        + "jopts = sys.argv[6:idx]\n"
        + "srcs = sys.argv[idx+1:ridx]\n"
        + "res = sys.argv[ridx+1:]\n"
        + "os.makedirs(os.path.dirname(os.path.abspath(out_jar)), exist_ok=True)\n"
        + "with tempfile.TemporaryDirectory() as td:\n"
        + "    if srcs:\n"
        + "        cmd = [javac, '-d', td]\n"
        + "        if cp: cmd += ['-cp', cp]\n"
        + "        cmd += jopts + srcs\n"
        + "        subprocess.run(cmd, check=True)\n"
        + "    for r in res:\n"
        + "        rel = r[len(pkg_prefix):] if (pkg_prefix and r.startswith(pkg_prefix)) else os.path.basename(r)\n"
        + "        dst = os.path.join(td, rel)\n"
        + "        os.makedirs(os.path.dirname(dst), exist_ok=True)\n"
        + "        shutil.copy2(r, dst)\n"
        + "    with zipfile.ZipFile(out_jar, 'w', compression=zipfile.ZIP_DEFLATED) as zf:\n"
        + "        zf.writestr('META-INF/MANIFEST.MF', 'Manifest-Version: 1.0\\n')\n"
        + "        for dp, _, fns in sorted(os.walk(td)):\n"
        + "            for fn in sorted(fns):\n"
        + "                full = os.path.join(dp, fn)\n"
        + "                arc = os.path.relpath(full, td).replace(os.sep, '/')\n"
        + "                zi = zipfile.ZipInfo(arc, date_time=(1980, 1, 1, 0, 0, 0))\n"
        + "                with open(full, 'rb') as fp:\n"
        + "                    zf.writestr(zi, fp.read())\n"
    )
    args = ["-c", driver, javac, jar_bin, out_jar.path, ":".join([j.path for j in cp_jars]), pkg_prefix]
    for opt in (javacopts or []):
        args.append(opt)
    args.append("--srcs")
    for f in java_srcs:
        args.append(f.path)
    args.append("--res")
    for r in resources:
        args.append(r.path)
    ctx.actions.run(
        executable = py,
        arguments = args,
        inputs = depset(java_srcs + list(resources) + cp_jars),
        outputs = [out_jar],
        mnemonic = "Javac",
        progress_message = "Building " + out_jar.short_path + " (" + str(len(java_srcs)) + " source files)",
    )
    return out_jar

def _java_library_impl(ctx, configured, state):
    dep_infos = [t[JavaInfo] for t in ctx.attr.deps if JavaInfo in t]
    rt_infos = [t[JavaInfo] for t in getattr(ctx.attr, "runtime_deps", []) if JavaInfo in t]
    exp_infos = [t[JavaInfo] for t in getattr(ctx.attr, "exports", []) if JavaInfo in t]
    srcs = list(ctx.files.srcs)
    resources = list(getattr(ctx.files, "resources", []))
    own_jars = []
    if srcs or resources:
        own_jars.append(_java_compile_jar(ctx, "lib" + ctx.label.name + ".jar", srcs, resources, dep_infos, getattr(ctx.attr, "javacopts", []), getattr(ctx.attr, "plugins", [])))
    info = _java_merge_info(own_jars, dep_infos, rt_infos, exp_infos)
    return [DefaultInfo(files = depset(own_jars)), info]

def _java_import_impl(ctx, configured, state):
    jars = list(ctx.files.jars)
    srcjars = [ctx.file.srcjar] if getattr(ctx.file, "srcjar", None) != None else []
    dep_infos = [t[JavaInfo] for t in ctx.attr.deps if JavaInfo in t]
    rt_infos = [t[JavaInfo] for t in getattr(ctx.attr, "runtime_deps", []) if JavaInfo in t]
    exp_infos = [t[JavaInfo] for t in getattr(ctx.attr, "exports", []) if JavaInfo in t]
    info = _java_merge_info(jars, dep_infos, rt_infos, exp_infos, srcjars = srcjars)
    return [DefaultInfo(files = depset(jars)), info]

def _java_plugin_impl(ctx, configured, state):
    dep_infos = [t[JavaInfo] for t in ctx.attr.deps if JavaInfo in t]
    srcs = list(ctx.files.srcs)
    own_jars = []
    if srcs:
        own_jars.append(_java_compile_jar(ctx, "lib" + ctx.label.name + ".jar", srcs, [], dep_infos, getattr(ctx.attr, "javacopts", []), []))
    pclass = getattr(ctx.attr, "processor_class", "") or ""
    info = _java_merge_info(own_jars, dep_infos, [], [], plugins = [pclass] if pclass else [])
    return [DefaultInfo(files = depset(own_jars)), info]

def _java_executable_impl(ctx, configured, state):
    dep_infos = [t[JavaInfo] for t in ctx.attr.deps if JavaInfo in t]
    rt_infos = [t[JavaInfo] for t in getattr(ctx.attr, "runtime_deps", []) if JavaInfo in t]
    srcs = list(ctx.files.srcs)
    resources = list(getattr(ctx.files, "resources", []))
    own_jars = []
    if srcs or resources:
        own_jars.append(_java_compile_jar(ctx, ctx.label.name + ".jar", srcs, resources, dep_infos, getattr(ctx.attr, "javacopts", []), getattr(ctx.attr, "plugins", [])))
    info = _java_merge_info(own_jars, dep_infos, rt_infos, [])
    rt_jars = _dedup(info.transitive_runtime_jars.to_list())
    main_class = getattr(ctx.attr, "main_class", "") or getattr(ctx.attr, "test_class", "") or ""
    if not main_class and srcs:
        base = srcs[0].basename[:-5] if srcs[0].basename.endswith(".java") else srcs[0].basename
        main_class = base
    java_bin = _cc_tool("java") or "java"
    jvm_flags = getattr(ctx.attr, "jvm_flags", []) or []
    launcher = ctx.outputs.executable
    cp_entries = ['"${RUNFILES_DIR}/' + _runfiles_path(j) + '"' for j in rt_jars]
    cp_join = ":".join(cp_entries)
    flags_str = " ".join([_shell_quote(f) for f in jvm_flags])
    script = (
        "#!/usr/bin/env bash\n"
        + "set -euo pipefail\n"
        + 'RUNFILES_DIR="${RUNFILES_DIR:-${TEST_SRCDIR:-$(cd "$(dirname "$0")" && pwd)/$(basename "$0").runfiles}}"\n'
        + "CP=" + (cp_join if cp_join else '""') + "\n"
        + "exec " + _shell_quote(java_bin) + (" " + flags_str if flags_str else "") + ' -cp "$CP" ' + _shell_quote(main_class) + ' "$@"\n'
    )
    ctx.actions.write(output = launcher, content = script, is_executable = True)
    rf = ctx.runfiles(files = [launcher] + rt_jars + list(ctx.files.data), collect_data = True)
    return [DefaultInfo(executable = launcher, files = depset([launcher] + own_jars), runfiles = rf), info]

# --- Swift rules ------------------------------------------------------------

def _swift_module_name(ctx):
    explicit = getattr(ctx.attr, "module_name", "") or ""
    if explicit:
        return explicit
    raw = (ctx.label.package + "_" + ctx.label.name) if ctx.label.package else ctx.label.name
    return _ident_sanitize(raw)

def _swift_library_impl(ctx, configured, state):
    srcs = list(ctx.files.srcs)
    mod_name = _swift_module_name(ctx)
    dep_swift = [t[SwiftInfo] for t in ctx.attr.deps if SwiftInfo in t]
    dep_cc = [t[CcInfo] for t in ctx.attr.deps if CcInfo in t]
    swiftc = _cc_tool("swiftc") or "swiftc"
    ar = _cc_tool("ar") or "ar"
    obj = ctx.actions.declare_file(ctx.label.name + ".o")
    swiftmod = ctx.actions.declare_file(mod_name + ".swiftmodule")
    archive = ctx.actions.declare_file("lib" + ctx.label.name + ".a")
    dep_mods = _dedup(depset([], transitive = [s.transitive_swiftmodules for s in dep_swift]).to_list())
    dep_mod_dirs = _dedup([m.dirname for m in dep_mods])
    dep_defines = _dedup(depset(getattr(ctx.attr, "defines", []) or [], transitive = [s.transitive_defines for s in dep_swift]).to_list())
    comp_cc = _cc_merge_compilation_contexts([c.compilation_context for c in dep_cc])
    args = ["-c", "-parse-as-library", "-module-name", mod_name, "-emit-module", "-emit-module-path", swiftmod.path, "-o", obj.path]
    for d in dep_mod_dirs:
        args.extend(["-I", d])
    for d in dep_defines:
        args.extend(["-D", d])
    for opt in (getattr(ctx.attr, "copts", []) or []):
        args.append(opt)
    for f in srcs:
        args.append(f.path)
    ctx.actions.run(
        executable = swiftc,
        arguments = args,
        inputs = depset(srcs + dep_mods, transitive = [comp_cc.headers]),
        outputs = [obj, swiftmod],
        mnemonic = "SwiftCompile",
        progress_message = "Compiling Swift module " + mod_name,
    )
    ctx.actions.run(
        executable = ar,
        arguments = ["rcs", archive.path, obj.path],
        inputs = depset([obj]),
        outputs = [archive],
        mnemonic = "CppArchive",
        progress_message = "Archiving " + archive.short_path,
    )
    info = SwiftInfo(
        direct_modules = [struct(name = mod_name, swiftmodule = swiftmod)],
        transitive_modules = depset([mod_name], transitive = [s.transitive_modules for s in dep_swift]),
        transitive_defines = depset(dep_defines),
        transitive_swiftmodules = depset([swiftmod], transitive = [s.transitive_swiftmodules for s in dep_swift]),
        transitive_libraries = depset([archive], transitive = [s.transitive_libraries for s in dep_swift]),
    )
    li = _cc_create_linker_input(owner = ctx.label, libraries = [_cc_create_library_to_link(static_library = archive)], user_link_flags = getattr(ctx.attr, "linkopts", []) or [])
    cc_info = CcInfo(compilation_context = comp_cc, linking_context = _cc_merge_linking_contexts([_cc_create_linking_context([li])] + [c.linking_context for c in dep_cc]))
    return [DefaultInfo(files = depset([archive, swiftmod])), info, cc_info]

def _swift_executable_impl(ctx, configured, state):
    srcs = list(ctx.files.srcs)
    mod_name = _swift_module_name(ctx)
    dep_swift = [t[SwiftInfo] for t in ctx.attr.deps if SwiftInfo in t]
    swiftc = _cc_tool("swiftc") or "swiftc"
    exe = ctx.outputs.executable
    dep_mods = _dedup(depset([], transitive = [s.transitive_swiftmodules for s in dep_swift]).to_list())
    dep_libs = _dedup(depset([], transitive = [s.transitive_libraries for s in dep_swift]).to_list())
    dep_mod_dirs = _dedup([m.dirname for m in dep_mods])
    dep_defines = _dedup(depset(getattr(ctx.attr, "defines", []) or [], transitive = [s.transitive_defines for s in dep_swift]).to_list())
    args = ["-module-name", mod_name, "-o", exe.path]
    for d in dep_mod_dirs:
        args.extend(["-I", d])
    for d in dep_defines:
        args.extend(["-D", d])
    for opt in (getattr(ctx.attr, "copts", []) or []):
        args.append(opt)
    for f in srcs:
        args.append(f.path)
    for lib in dep_libs:
        args.append(lib.path)
    for opt in (getattr(ctx.attr, "linkopts", []) or []):
        args.append(opt)
    ctx.actions.run(
        executable = swiftc,
        arguments = args,
        inputs = depset(srcs + dep_mods + dep_libs),
        outputs = [exe],
        mnemonic = "SwiftLink",
        progress_message = "Linking Swift target " + str(ctx.label),
    )
    rf = ctx.runfiles(files = [exe] + list(ctx.files.data), collect_data = True)
    info = SwiftInfo(
        direct_modules = [],
        transitive_modules = depset([mod_name], transitive = [s.transitive_modules for s in dep_swift]),
        transitive_defines = depset(dep_defines),
        transitive_swiftmodules = depset(dep_mods),
        transitive_libraries = depset(dep_libs),
    )
    return [DefaultInfo(executable = exe, files = depset([exe]), runfiles = rf), info]

# --- Android rules ----------------------------------------------------------

def _android_library_impl(ctx, configured, state):
    dep_java = [t[JavaInfo] for t in ctx.attr.deps if JavaInfo in t]
    dep_android = [t[AndroidInfo] for t in ctx.attr.deps if AndroidInfo in t]
    exp_java = [t[JavaInfo] for t in getattr(ctx.attr, "exports", []) if JavaInfo in t]
    srcs = list(ctx.files.srcs)
    res_files = list(getattr(ctx.files, "resource_files", []))
    assets = list(getattr(ctx.files, "assets", []))
    manifest = getattr(ctx.file, "manifest", None)
    own_jars = []
    if srcs:
        own_jars.append(_java_compile_jar(ctx, "lib" + ctx.label.name + ".jar", srcs, [], dep_java, getattr(ctx.attr, "javacopts", []), []))
    jinfo = _java_merge_info(own_jars, dep_java, [], exp_java)
    ainfo = AndroidInfo(
        manifest = manifest,
        resource_files = depset(res_files, transitive = [a.resource_files for a in dep_android]),
        assets = depset(assets, transitive = [a.assets for a in dep_android]),
        java_info = jinfo,
        aar = None,
        apk = None,
        merged_manifest = manifest,
    )
    return [DefaultInfo(files = depset(own_jars)), jinfo, ainfo]

def _aar_import_impl(ctx, configured, state):
    aar = getattr(ctx.file, "aar", None)
    dep_java = [t[JavaInfo] for t in ctx.attr.deps if JavaInfo in t]
    dep_android = [t[AndroidInfo] for t in ctx.attr.deps if AndroidInfo in t]
    own_jars = [aar] if aar != None else []
    jinfo = _java_merge_info(own_jars, dep_java, [], [])
    ainfo = AndroidInfo(
        manifest = None,
        resource_files = depset([], transitive = [a.resource_files for a in dep_android]),
        assets = depset([], transitive = [a.assets for a in dep_android]),
        java_info = jinfo,
        aar = aar,
        apk = None,
        merged_manifest = None,
    )
    return [DefaultInfo(files = depset(own_jars)), jinfo, ainfo]

def _android_binary_impl(ctx, configured, state):
    dep_java = [t[JavaInfo] for t in ctx.attr.deps if JavaInfo in t]
    dep_android = [t[AndroidInfo] for t in ctx.attr.deps if AndroidInfo in t]
    srcs = list(ctx.files.srcs)
    res_files = list(getattr(ctx.files, "resource_files", []))
    assets = list(getattr(ctx.files, "assets", []))
    manifest = getattr(ctx.file, "manifest", None)
    own_jars = []
    if srcs:
        own_jars.append(_java_compile_jar(ctx, ctx.label.name + ".jar", srcs, [], dep_java, getattr(ctx.attr, "javacopts", []), []))
    jinfo = _java_merge_info(own_jars, dep_java, [], [])
    rt_jars = _dedup(jinfo.transitive_runtime_jars.to_list())
    all_res = _dedup(depset(res_files, transitive = [a.resource_files for a in dep_android]).to_list())
    all_assets = _dedup(depset(assets, transitive = [a.assets for a in dep_android]).to_list())
    apk = ctx.actions.declare_file(ctx.label.name + ".apk")
    py = _cc_tool("python3") or "/usr/bin/python3"
    d8 = _cc_tool("d8") or ""
    apk_py = (
        "import os, subprocess, sys, tempfile, zipfile\n"
        + "apk_out, manifest, d8 = sys.argv[1:4]\n"
        + "j_idx = sys.argv.index('--jars')\n"
        + "r_idx = sys.argv.index('--res')\n"
        + "jars = sys.argv[j_idx+1:r_idx]\n"
        + "res = sys.argv[r_idx+1:]\n"
        + "os.makedirs(os.path.dirname(os.path.abspath(apk_out)), exist_ok=True)\n"
        + "with tempfile.TemporaryDirectory() as td:\n"
        + "    dex_files = []\n"
        + "    if d8 and jars:\n"
        + "        subprocess.run([d8, '--output', td] + jars, check=True)\n"
        + "        dex_files = sorted([os.path.join(td, f) for f in os.listdir(td) if f.endswith('.dex')])\n"
        + "    with zipfile.ZipFile(apk_out, 'w', compression=zipfile.ZIP_DEFLATED) as zf:\n"
        + "        if manifest and os.path.exists(manifest):\n"
        + "            zf.write(manifest, 'AndroidManifest.xml')\n"
        + "        else:\n"
        + "            zf.writestr('AndroidManifest.xml', '<manifest/>')\n"
        + "        for df in dex_files:\n"
        + "            zf.write(df, os.path.basename(df))\n"
        + "        if not dex_files:\n"
        + "            for j in jars:\n"
        + "                zf.write(j, 'lib/' + os.path.basename(j))\n"
        + "        for r in res:\n"
        + "            zf.write(r, 'res/' + os.path.basename(r))\n"
    )
    args = ["-c", apk_py, apk.path, manifest.path if manifest != None else "", d8, "--jars"]
    args.extend([j.path for j in rt_jars])
    args.append("--res")
    args.extend([r.path for r in all_res + all_assets])
    in_files = list(rt_jars) + list(all_res) + list(all_assets) + ([manifest] if manifest != None else [])
    ctx.actions.run(
        executable = py,
        arguments = args,
        inputs = depset(in_files),
        outputs = [apk],
        mnemonic = "ApkBuilder",
        progress_message = "Packaging Android APK " + apk.short_path,
    )
    ainfo = AndroidInfo(
        manifest = manifest,
        resource_files = depset(all_res),
        assets = depset(all_assets),
        java_info = jinfo,
        aar = None,
        apk = apk,
        merged_manifest = manifest,
    )
    return [DefaultInfo(files = depset([apk])), jinfo, ainfo]

_PROTO_ATTRS = {
    "srcs": attr.label_list(allow_files = True),
    "deps": attr.label_list(),
    "exports": attr.label_list(),
    "strip_import_prefix": attr.string(),
    "import_prefix": attr.string(),
    "data": attr.label_list(allow_files = True),
}

_LANG_PROTO_ATTRS = {
    "deps": attr.label_list(),
    "data": attr.label_list(allow_files = True),
}

_JAVA_ATTRS = {
    "srcs": attr.label_list(allow_files = True),
    "resources": attr.label_list(allow_files = True),
    "deps": attr.label_list(),
    "runtime_deps": attr.label_list(),
    "exports": attr.label_list(),
    "plugins": attr.label_list(),
    "data": attr.label_list(allow_files = True),
    "javacopts": attr.string_list(),
    "jvm_flags": attr.string_list(),
    "main_class": attr.string(),
    "test_class": attr.string(),
    "neverlink": attr.bool(),
    "processor_class": attr.string(),
    "jars": attr.label_list(allow_files = True),
    "srcjar": attr.label(allow_single_file = True),
}

_SWIFT_ATTRS = {
    "srcs": attr.label_list(allow_files = True),
    "deps": attr.label_list(),
    "data": attr.label_list(allow_files = True),
    "module_name": attr.string(),
    "copts": attr.string_list(),
    "defines": attr.string_list(),
    "linkopts": attr.string_list(),
    "alwayslink": attr.bool(),
    "private_deps": attr.label_list(),
}

_ANDROID_ATTRS = {
    "srcs": attr.label_list(allow_files = True),
    "deps": attr.label_list(),
    "exports": attr.label_list(),
    "data": attr.label_list(allow_files = True),
    "manifest": attr.label(allow_single_file = True),
    "resource_files": attr.label_list(allow_files = True),
    "assets": attr.label_list(allow_files = True),
    "assets_dir": attr.string(),
    "custom_package": attr.string(),
    "javacopts": attr.string_list(),
    "jvm_flags": attr.string_list(),
    "test_class": attr.string(),
    "aar": attr.label(allow_single_file = True),
    "multidex": attr.string(),
}

_LANG_NATIVE_RULES = {
    "sh_library": _native("sh_library", _sh_library_impl, {
        "srcs": attr.label_list(allow_files = True),
        "deps": attr.label_list(),
        "data": attr.label_list(allow_files = True),
    }),
    "sh_binary": _native("sh_binary", _sh_executable_impl, {
        "srcs": attr.label_list(allow_files = True, mandatory = True),
        "deps": attr.label_list(),
        "data": attr.label_list(allow_files = True),
    }, executable = True),
    "sh_test": _native("sh_test", _sh_executable_impl, {
        "srcs": attr.label_list(allow_files = True, mandatory = True),
        "deps": attr.label_list(),
        "data": attr.label_list(allow_files = True),
    }, test = True),
    "cc_library": _native("cc_library", _cc_library_impl, _CC_LIBRARY_ATTRS),
    "cc_binary": _native("cc_binary", _cc_binary_or_test_impl, _CC_BINARY_ATTRS, executable = True),
    "cc_test": _native("cc_test", _cc_binary_or_test_impl, _CC_BINARY_ATTRS, test = True),
    "cc_import": _native("cc_import", _cc_import_impl, {
        "hdrs": attr.label_list(allow_files = True),
        "static_library": attr.label(allow_single_file = True),
        "pic_static_library": attr.label(allow_single_file = True),
        "shared_library": attr.label(allow_single_file = True),
        "interface_library": attr.label(allow_single_file = True),
        "alwayslink": attr.bool(),
        "includes": attr.string_list(),
        "system_provided": attr.bool(),
        "deps": attr.label_list(),
        "data": attr.label_list(allow_files = True),
    }),
    "cc_shared_library": _native("cc_shared_library", _cc_binary_or_test_impl, _CC_BINARY_ATTRS, executable = True),
    "cc_toolchain": _native("cc_toolchain", _cc_toolchain_alias_impl, {
        "toolchain_identifier": attr.string(),
        "toolchain_config": attr.label(),
        "all_files": attr.label(),
        "compiler_files": attr.label(),
        "dwp_files": attr.label(),
        "linker_files": attr.label(),
        "objcopy_files": attr.label(),
        "strip_files": attr.label(),
        "ar_files": attr.label(),
        "as_files": attr.label(),
        "supports_param_files": attr.bool(),
    }),
    "cc_toolchain_alias": _native("cc_toolchain_alias", _cc_toolchain_alias_impl, {}),
    "py_library": _native("py_library", _py_library_impl, _PY_ATTRS),
    "py_binary": _native("py_binary", _py_executable_impl, _PY_ATTRS, executable = True),
    "py_test": _native("py_test", _py_executable_impl, _PY_ATTRS, test = True),
    "py_runtime": _native("py_runtime", _toolchain_impl, {
        "files": attr.label_list(allow_files = True),
        "interpreter": attr.label(allow_single_file = True),
        "interpreter_path": attr.string(),
        "python_version": attr.string(),
        "stub_shebang": attr.string(),
    }),
    "go_library": _native("go_library", _go_library_impl, _GO_ATTRS),
    "go_source": _native("go_source", _go_library_impl, _GO_ATTRS),
    "go_embed_data": _native("go_embed_data", _go_library_impl, _GO_ATTRS),
    "go_binary": _native("go_binary", _go_binary_impl, _GO_ATTRS, executable = True),
    "go_test": _native("go_test", _go_test_impl, _GO_ATTRS, test = True),
    "rust_library": _native("rust_library", _rust_library_impl, _RUST_ATTRS),
    "rust_proc_macro": _native("rust_proc_macro", _rust_proc_macro_impl, _RUST_ATTRS),
    "rust_binary": _native("rust_binary", _rust_binary_impl, _RUST_ATTRS, executable = True),
    "rust_test": _native("rust_test", _rust_test_impl, _RUST_ATTRS, test = True),
    "cargo_build_script": _native("cargo_build_script", _cargo_build_script_impl, _RUST_ATTRS),
    "proto_library": _native("proto_library", _proto_library_impl, _PROTO_ATTRS),
    "cc_proto_library": _native("cc_proto_library", _cc_proto_library_impl, _LANG_PROTO_ATTRS),
    "py_proto_library": _native("py_proto_library", _py_proto_library_impl, _LANG_PROTO_ATTRS),
    "java_proto_library": _native("java_proto_library", _java_proto_library_impl, _LANG_PROTO_ATTRS),
    "rust_proto_library": _native("rust_proto_library", _rust_proto_library_impl, _LANG_PROTO_ATTRS),
    "java_library": _native("java_library", _java_library_impl, _JAVA_ATTRS),
    "java_binary": _native("java_binary", _java_executable_impl, _JAVA_ATTRS, executable = True),
    "java_test": _native("java_test", _java_executable_impl, _JAVA_ATTRS, test = True),
    "java_import": _native("java_import", _java_import_impl, _JAVA_ATTRS),
    "java_plugin": _native("java_plugin", _java_plugin_impl, _JAVA_ATTRS),
    "swift_library": _native("swift_library", _swift_library_impl, _SWIFT_ATTRS),
    "swift_binary": _native("swift_binary", _swift_executable_impl, _SWIFT_ATTRS, executable = True),
    "swift_test": _native("swift_test", _swift_executable_impl, _SWIFT_ATTRS, test = True),
    "android_library": _native("android_library", _android_library_impl, _ANDROID_ATTRS),
    "android_binary": _native("android_binary", _android_binary_impl, _ANDROID_ATTRS),
    "android_local_test": _native("android_local_test", _java_executable_impl, _ANDROID_ATTRS, test = True),
    "aar_import": _native("aar_import", _aar_import_impl, _ANDROID_ATTRS),
}
'''
