def _c_attr(ctx, key, default):
    return _configured_attr(ctx, key, default)

def _c_parent_dirs(paths):
    out = []
    for path in paths:
        parent = _parent_dir(path)
        if parent and parent not in out:
            out.append(parent)
    return out

def _c_globs(patterns):
    if not patterns:
        return []
    return glob(patterns)

def _c_path_attr(ctx, key):
    return [_package_relative(ctx, path) for path in _c_attr(ctx, key, [])]

# With `include_prefix` or `strip_include_prefix`, dependents see the public
# headers only under the virtual root. Otherwise they see each header's
# directory first and the virtual root, which holds every public header at its
# workspace path, last.
def _c_include_dirs(ctx, headers, virtual_root, prefixed):
    includes = []
    includes.extend(_c_path_attr(ctx, "includes"))
    if not prefixed:
        includes.extend(_c_parent_dirs(headers))
    if virtual_root:
        includes.append(virtual_root)
    return _unique(includes)

def _c_dynamic_library_records(paths, abi):
    records = []
    if not abi:
        return records
    for path in paths:
        if path:
            records.append({"abi": abi, "path": path})
    return records

def _c_collect_android_native_libraries(deps, own):
    out = []
    out.extend(own)
    for dep in deps:
        out.extend(dep.get("transitive_android_native_libraries") or [])
        out.extend(dep.get("android_native_libraries") or [])
    return _unique_native_libraries(out)

def _c_output_extension(kind):
    os = host_os()
    if kind == "static":
        return ".lib" if os == "windows" else ".a"
    if kind == "shared":
        if os == "windows":
            return ".dll"
        if os == "macos":
            return ".dylib"
        return ".so"
    if kind == "object":
        return ".obj" if os == "windows" else ".o"
    return ""

def _c_library_name(ctx):
    name = _c_attr(ctx, "output_name", "") or ctx["label"]["name"]
    if host_os() == "windows":
        return name + _c_output_extension("static")
    return "lib" + name + _c_output_extension("static")

_C_SOURCE_EXTENSIONS = [".c", ".cc", ".cpp", ".cxx"]
_C_HEADER_EXTENSIONS = [".h", ".hh", ".hpp", ".hxx", ".inc"]

# Headers listed in `srcs`, including ones another target generates, are
# private: this target's compile actions read them and search their
# directories, and dependents do not see them.
def _c_sources(ctx):
    files = glob(ctx["srcs"])
    return (_filter_by_extensions(files, _C_SOURCE_EXTENSIONS), _filter_by_extensions(files, _C_HEADER_EXTENSIONS))

def _c_headers(ctx):
    headers = []
    headers.extend(_c_path_attr(ctx, "hdrs"))
    headers.extend(_c_globs(_c_attr(ctx, "header_globs", [])))
    headers.extend(_c_path_attr(ctx, "textual_hdrs"))
    return _unique(headers)

def _c_check_virtual_segment(ctx, attribute, value):
    for part in value.split("/"):
        if part == "..":
            _diagnostic_fail(
                "c_invalid_include_prefix",
                attribute,
                ctx["label"]["id"] + ": `" + attribute + "` value `" + value + "` contains `..`",
                "Set `" + attribute + "` to a path without `..` segments, such as `" + "/".join([p for p in value.split("/") if p and p != ".."]) + "`",
            )

# The path dependents include `header` under: `strip_include_prefix` cut off,
# package-relative unless it starts with `/`, then `include_prefix` added, as
# Bazel's cc_library does.
def _c_virtual_header_path(ctx, header, strip, prefix):
    path = header
    if strip:
        parts = [part for part in strip.split("/") if part and part != "."]
        package = ctx["label"]["package"]
        if not strip.startswith("/") and package:
            parts = package.split("/") + parts
        root = "/".join(parts)
        if root:
            if not header.startswith(root + "/"):
                _diagnostic_fail(
                    "c_header_outside_strip_include_prefix",
                    "strip_include_prefix",
                    ctx["label"]["id"] + ": header `" + header + "` is not under `strip_include_prefix` `" + strip + "`, which names `" + root + "`",
                    "Set `strip_include_prefix` to a directory that contains every public header, such as `" + _parent_dir(header) + "` written as `/" + _parent_dir(header) + "`, or move `" + header + "` under `" + root + "`",
                )
            path = header[len(root) + 1:]
    prefix = prefix.strip("/")
    return prefix + "/" + path if prefix else path

# Copies the public headers to the layout `include_prefix` and
# `strip_include_prefix` describe, or to their workspace paths when neither is
# set, as Bazel's `_virtual_includes` does. Returns the copies, their root, and
# whether a prefix applies. Only declared headers are reachable through it.
def _c_virtual_includes(ctx, headers):
    strip = _c_attr(ctx, "strip_include_prefix", "")
    prefix = _c_attr(ctx, "include_prefix", "")
    prefixed = bool(strip or prefix)
    if prefixed:
        _c_check_virtual_segment(ctx, "strip_include_prefix", strip)
        _c_check_virtual_segment(ctx, "include_prefix", prefix)
    copies = []
    root = ""
    for header in headers:
        virtual = _c_virtual_header_path(ctx, header, strip, prefix) if prefixed else header
        copy = declare_output("_virtual_includes/" + virtual)
        root = copy[:len(copy) - len(virtual) - 1]
        copy_path(
            header,
            copy,
            inputs = [header],
            identifier = ctx["label"]["id"] + ":c-virtual-include:" + virtual,
            display_name = "Stage C header " + virtual,
            source_files = _action_source_files([header]),
        )
        copies.append(copy)
    return (copies, root, prefixed)

def _c_compile_args(src, obj, attrs, compile_context, private_include_dirs):
    args = [
        "-c",
        src,
        "-o",
        obj,
        cmd_args(compile_context["defines"], format = "-D{}"),
        cmd_args(private_include_dirs, before_each = "-I"),
        cmd_args(compile_context["include_dirs"], before_each = "-I"),
        cmd_args(compile_context["quote_include_dirs"], before_each = "-I"),
        cmd_args(compile_context["system_include_dirs"], before_each = "-isystem"),
        cmd_args(compile_context["framework_include_dirs"], before_each = "-F"),
    ]
    args.extend(attrs.get("copts") or [])
    return args

def _c_compile_context(ctx, headers, include_dirs):
    deps = ctx["deps"]
    return {
        "headers": _collect_transitive_set(deps, "transitive_headers", headers),
        "include_dirs": _collect_transitive_set(deps, "transitive_include_dirs", include_dirs),
        "quote_include_dirs": _collect_transitive_set(deps, "transitive_quote_include_dirs", _c_path_attr(ctx, "quote_includes")),
        "system_include_dirs": _collect_transitive_set(deps, "transitive_system_include_dirs", _c_path_attr(ctx, "system_includes")),
        "framework_include_dirs": _collect_transitive_set(deps, "transitive_framework_include_dirs", _c_path_attr(ctx, "framework_includes")),
        "defines": _collect_transitive_set(deps, "transitive_defines", _c_attr(ctx, "defines", [])),
    }

def _c_link_context(ctx, archive):
    deps = ctx["deps"]
    own_static = [archive] if archive else []
    own_dynamic = _c_path_attr(ctx, "dynamic_libraries")
    own_linkopts = _c_attr(ctx, "linkopts", [])
    static_libraries = _collect_transitive_set(deps, "transitive_static_libraries", own_static)
    dynamic_libraries = _collect_transitive_set(deps, "transitive_dynamic_libraries", own_dynamic)
    linkopt_groups = _linkopt_groups(
        ctx["label"]["id"],
        own_linkopts,
        [_dep_linkopt_groups(dep, dep.get("transitive_linkopts")) for dep in deps],
    )
    return {
        "static_libraries": static_libraries,
        "dynamic_libraries": dynamic_libraries,
        "linkopts": _linkopts_of_groups(linkopt_groups),
        "linkopt_groups": linkopt_groups,
    }

def _c_toolchain(ctx, sources):
    uses_c = False
    uses_cxx = False
    for src in sources:
        if _c_source_uses_cxx(src):
            uses_cxx = True
        else:
            uses_c = True
        if uses_c and uses_cxx:
            break
    identity = "struo.c.v2\x00host\x00" + host_os() + "\x00" + host_arch()
    cc = ""
    if uses_c:
        cc = _c_attr(ctx, "compiler", "") or host_which("cc")
        cc_version = host_command([cc, "--version"]).strip()
        identity = identity + "\x00cc\x00" + cc + "\x00" + cc_version
    cxx = ""
    if uses_cxx:
        cxx = _c_attr(ctx, "cxx_compiler", "") or host_which("c++")
        cxx_version = host_command([cxx, "--version"]).strip()
        identity = identity + "\x00cxx\x00" + cxx + "\x00" + cxx_version
    ar = _c_attr(ctx, "archiver", "") or host_which("ar")
    identity = identity + "\x00ar\x00" + ar + "\x00" + _c_attr(ctx, "archiver_identity", "")
    return (cc, cxx, ar, identity)

def _c_source_uses_cxx(src):
    return _ends_with(src, ".cc") or _ends_with(src, ".cpp") or _ends_with(src, ".cxx")

def _c_object_output(src):
    return declare_output("objects/" + src + _c_output_extension("object"))

def _c_library_impl(ctx):
    attrs = _configured_attrs(ctx)
    sources, private_headers = _c_sources(ctx)
    private_include_dirs = _c_parent_dirs(private_headers)
    headers = _c_headers(ctx)
    virtual_headers, virtual_root, prefixed = _c_virtual_includes(ctx, headers)
    include_dirs = _c_include_dirs(ctx, headers, virtual_root, prefixed)
    public_headers = _unique(headers + virtual_headers)
    compile_context = _c_compile_context(ctx, public_headers, include_dirs)
    llvm_ir_mode = _c_attr(ctx, "llvm_ir_mode", "")
    llvm_ir_partitions = _c_attr(ctx, "llvm_ir_partitions", 0)
    llvm_opt_level = _c_attr(ctx, "llvm_opt_level", "3")
    objects = []
    own_llvm_units = []
    archive = ""
    uses_cxx = False
    for src in sources:
        if _c_source_uses_cxx(src):
            uses_cxx = True
            break
    if not uses_cxx:
        for dep in ctx["deps"]:
            if dep.get("llvm_ir_uses_cxx"):
                uses_cxx = True
                break

    if len(sources) > 0:
        if llvm_ir_mode in ("thin_lto", "partitioned"):
            opt_flag = _llvm_ir_opt_flag(llvm_opt_level)
            partitions = llvm_ir_partitions if llvm_ir_partitions > 1 else (1 if llvm_ir_mode == "thin_lto" else 4)
            tc = _llvm_ir_toolchain(
                ctx,
                needs_cxx = uses_cxx,
                needs_lld = False,
                needs_python = partitions > 1,
                needs_ar = True,
            )
            env = _c_attr(ctx, "env", {})
            for src in sources:
                compiler = tc["clangxx"] if _c_source_uses_cxx(src) else tc["clang"]
                safe_src = _llvm_ir_safe_name(src)
                compile_inputs = transitive_set(direct = [src] + private_headers, transitive = [compile_context["headers"]])
                base_args = [
                    opt_flag,
                    "-fPIC",
                    cmd_args(compile_context["defines"], format = "-D{}"),
                    cmd_args(private_include_dirs, before_each = "-I"),
                    cmd_args(compile_context["include_dirs"], before_each = "-I"),
                    cmd_args(compile_context["quote_include_dirs"], before_each = "-I"),
                    cmd_args(compile_context["system_include_dirs"], before_each = "-isystem"),
                    cmd_args(compile_context["framework_include_dirs"], before_each = "-F"),
                ] + (attrs.get("copts") or [])
                if llvm_ir_mode == "thin_lto" and partitions <= 1:
                    prelink_o = declare_output("llvm_ir/prelink/" + safe_src + ".o")
                    indexing_o = declare_output("llvm_ir/prelink/" + safe_src + ".indexing.o")
                    run_action(
                        display_name = "Compile ThinLTO " + opt_flag + " · " + src,
                        resources = {"memory_bytes": 1024 * 1024 * 1024},
                        presentation = _action_metadata(context = [_action_context("c.language", "C++" if _c_source_uses_cxx(src) else "C"), _action_context("llvm.stage", "thinlto-prelink")]),
                        source_files = _action_source_files([src]),
                        argv = [compiler] + base_args + ["-ffunction-sections", "-fdata-sections", "-flto=thin", "-fthin-link-bitcode=" + indexing_o, "-c", src, "-o", prelink_o],
                        inputs = compile_inputs,
                        outputs = [prelink_o, indexing_o],
                        depends_on_prior_actions = False,
                        env = env,
                        toolchain_identity = tc["identity"],
                        identifier = ctx["label"]["id"] + ":c-thinlto:" + safe_src,
                    )
                    own_llvm_units.append({
                        "id": _llvm_ir_safe_name(ctx["label"]["id"] + "_" + safe_src),
                        "bitcode": prelink_o,
                        "indexing_bitcode": indexing_o,
                        "flags": [],
                    })
                    objects.append(prelink_o)
                else:
                    raw_ll = declare_output("llvm_ir/raw/" + safe_src + ".raw.ll")
                    run_action(
                        display_name = "Emit raw LLVM IR · " + src,
                        resources = {"memory_bytes": 1024 * 1024 * 1024},
                        presentation = _action_metadata(context = [_action_context("c.language", "C++" if _c_source_uses_cxx(src) else "C"), _action_context("llvm.stage", "emit-ir")]),
                        source_files = _action_source_files([src]),
                        argv = [compiler] + base_args + ["-Xclang", "-disable-llvm-passes", "-S", "-emit-llvm", src, "-o", raw_ll],
                        inputs = compile_inputs,
                        outputs = [raw_ll],
                        depends_on_prior_actions = False,
                        env = env,
                        toolchain_identity = tc["identity"],
                        identifier = ctx["label"]["id"] + ":c-emit-ir:" + safe_src,
                    )
                    shards = _llvm_ir_partition_module(ctx, raw_ll, False, partitions, safe_src, tc, env, source_files = [src])
                    shard_units, shard_objs = _llvm_ir_prelink_shards(
                        ctx,
                        shards,
                        llvm_opt_level,
                        llvm_ir_mode,
                        tc,
                        env,
                        gc_sections = True,
                        source_files = [src],
                    )
                    own_llvm_units.extend(shard_units)
                    objects.extend(shard_objs)

            archive = declare_output(_c_library_name(ctx))
            run_action(
                display_name = "Archive C library · " + ctx["label"]["name"],
                resources = {"memory_bytes": 512 * 1024 * 1024},
                source_files = _action_source_files(objects),
                argv = [tc["ar"], "crs", archive] + objects,
                inputs = objects,
                outputs = [archive],
                clean_paths = [archive],
                depends_on_prior_actions = False,
                env = env,
                toolchain_identity = tc["identity"],
                identifier = ctx["label"]["id"] + ":c-archive",
            )
        else:
            cc, cxx, ar, identity = _c_toolchain(ctx, sources)
            for src in sources:
                obj = _c_object_output(src)
                compiler = cxx if _c_source_uses_cxx(src) else cc
                run_action(
                    display_name = "Compile " + src,
                    resources = {"memory_bytes": 1024 * 1024 * 1024},
                    presentation = _action_metadata(context = [_action_context("c.language", "C++" if _c_source_uses_cxx(src) else "C")]),
                    source_files = _action_source_files([src]),
                    argv = [compiler] + _c_compile_args(src, obj, attrs, compile_context, private_include_dirs),
                    inputs = transitive_set(direct = [src] + private_headers, transitive = [compile_context["headers"]]),
                    outputs = [obj],
                    depends_on_prior_actions = False,
                    env = _c_attr(ctx, "env", {}),
                    toolchain_identity = identity,
                    identifier = ctx["label"]["id"] + ":c-compile:" + src,
                )
                objects.append(obj)

            archive = declare_output(_c_library_name(ctx))
            run_action(
                display_name = "Archive C library · " + ctx["label"]["name"],
                resources = {"memory_bytes": 512 * 1024 * 1024},
                source_files = _action_source_files(objects),
                argv = [ar, "crs", archive] + objects,
                inputs = objects,
                outputs = [archive],
                clean_paths = [archive],
                depends_on_prior_actions = not _c_attr(ctx, "deterministic_archive", False),
                env = _c_attr(ctx, "env", {}),
                toolchain_identity = identity,
                identifier = ctx["label"]["id"] + ":c-archive",
            )

    link_context = _c_link_context(ctx, archive)
    dep_llvm_units, dep_replaced_map = _llvm_ir_collect_deps(ctx["deps"], own_llvm_units)
    replaced_archives = list(dep_replaced_map.keys())
    replaces_archive = archive if (llvm_ir_mode == "thin_lto" and archive) else ""
    if replaces_archive and replaces_archive not in replaced_archives:
        replaced_archives.append(replaces_archive)
    data = _c_globs(_c_attr(ctx, "data", []))
    transitive_data = _collect_transitive_set(ctx["deps"], "transitive_data", data)
    android_abi = _c_attr(ctx, "android_abi", "")
    android_native_libraries = _c_dynamic_library_records(_c_path_attr(ctx, "dynamic_libraries"), android_abi)
    transitive_android_native_libraries = _c_collect_android_native_libraries(ctx["deps"], android_native_libraries)
    return {
        "c_provider": True,
        "llvm_ir_provider": len(dep_llvm_units) > 0,
        "llvm_ir_units": own_llvm_units,
        "transitive_llvm_ir_units": dep_llvm_units,
        "llvm_ir_replaces_archive": replaces_archive,
        "transitive_llvm_ir_replaced_archives": replaced_archives,
        "llvm_ir_uses_cxx": uses_cxx,
        "label_id": ctx["label"]["id"],
        "target_kind": "c_library",
        "archive": archive,
        "static_library": archive,
        "static_libraries": [archive] if archive else [],
        "dynamic_libraries": _c_path_attr(ctx, "dynamic_libraries"),
        "objects": objects,
        "headers": public_headers,
        "include_dirs": include_dirs,
        "quote_include_dirs": _c_path_attr(ctx, "quote_includes"),
        "system_include_dirs": _c_path_attr(ctx, "system_includes"),
        "framework_include_dirs": _c_path_attr(ctx, "framework_includes"),
        "defines": _c_attr(ctx, "defines", []),
        "copts": _c_attr(ctx, "copts", []),
        "linkopts": _c_attr(ctx, "linkopts", []),
        "transitive_headers": compile_context["headers"],
        "transitive_include_dirs": compile_context["include_dirs"],
        "transitive_quote_include_dirs": compile_context["quote_include_dirs"],
        "transitive_system_include_dirs": compile_context["system_include_dirs"],
        "transitive_framework_include_dirs": compile_context["framework_include_dirs"],
        "transitive_defines": compile_context["defines"],
        "transitive_static_libraries": link_context["static_libraries"],
        "transitive_dynamic_libraries": link_context["dynamic_libraries"],
        "transitive_linkopts": link_context["linkopts"],
        "transitive_linkopt_groups": link_context["linkopt_groups"],
        "transitive_data": transitive_data,
        "affected_inputs": _unique(sources + private_headers + headers + transitive_data.to_list()),
        "default_output": archive,
        "transitive_archives": link_context["static_libraries"],
        "transitive_android_native_libraries": transitive_android_native_libraries,
        "android_native_libraries": android_native_libraries,
    }

_C_LIBRARY_ATTRS = [
    attr("compiler", "string", docs = "Path to the C compiler. Defaults to resolving `cc` on PATH.", configurable = False),
    attr("cxx_compiler", "string", docs = "Path to the C++ compiler. Defaults to resolving `c++` on PATH.", configurable = False),
    attr("archiver", "string", docs = "Path to the static library archiver. Defaults to resolving `ar` on PATH.", configurable = False),
    attr("archiver_identity", "string", docs = "Optional stable identity for the archiver executable, such as a version or content digest, folded into compile and archive cache keys.", configurable = False),
    attr("deterministic_archive", "bool", default = "false", docs = "Allow archive reuse across recompilation when the archiver depends only on its declared object inputs, options, and environment, not source files or object timestamps or ownership.", configurable = False),
    attr("hdrs", "list<string>", default = "[]", docs = "Public header files exposed to dependents."),
    attr("header_globs", "list<string>", default = "[]", docs = "Public header glob patterns exposed to dependents."),
    attr("textual_hdrs", "list<string>", default = "[]", docs = "Public headers that sources include textually instead of as standalone headers, such as `.inc` fragments. Struo treats them like `hdrs`: this target's compiles and dependents read them."),
    attr("include_prefix", "string", docs = "Prefix added to the path dependents include public headers under, after `strip_include_prefix` is removed. Setting it or `strip_include_prefix` copies the headers into a generated include directory, as Bazel does."),
    attr("strip_include_prefix", "string", docs = "Prefix removed from public header paths before `include_prefix` is added. Package-relative, or workspace-relative when it starts with `/`. Every public header must lie under it."),
    attr("includes", "list<string>", default = "[]", docs = "Public include directories propagated to dependents."),
    attr("quote_includes", "list<string>", default = "[]", docs = "Public quote include directories propagated as regular include directories."),
    attr("system_includes", "list<string>", default = "[]", docs = "Public system include directories propagated to dependents."),
    attr("framework_includes", "list<string>", default = "[]", docs = "Public framework search directories propagated to dependents."),
    attr("defines", "list<string>", default = "[]", docs = "Definitions propagated to dependent compile actions."),
    attr("copts", "list<string>", default = "[]", docs = "Compiler flags used by this target's C and C++ compile actions."),
    attr("linkopts", "list<string>", default = "[]", docs = "Linker flags propagated to dependent link actions."),
    attr("dynamic_libraries", "list<string>", default = "[]", docs = "Prebuilt dynamic libraries propagated to dependent link actions."),
    attr("android_abi", "string", docs = "Android Application Binary Interface directory for dynamic_libraries, such as `arm64-v8a`.", configurable = False),
    attr("data", "list<string>", default = "[]", docs = "Runtime data globs propagated to dependents."),
    attr("env", "map<string, string>", default = "{}", docs = "Environment variables passed to compile and archive actions."),
    attr("output_name", "string", docs = "Static library output name without prefix or extension. Defaults to the target name.", configurable = False),
    attr("llvm_ir_mode", "string", default = "", allowed_values = ["", "thin_lto", "partitioned"], docs = "Optional LLVM IR orchestration mode: `thin_lto` emits ThinLTO pre-link and minimized indexing bitcode for `llvm_binary`; `partitioned` splits raw IR into content-stable shards optimized in parallel before archiving.", configurable = False),
    attr("llvm_ir_partitions", "int", default = "0", docs = "Number of deterministic LLVM IR shards per translation unit when `llvm_ir_mode` is set. Values <= 1 compile each translation unit directly.", configurable = False),
    attr("llvm_opt_level", "string", default = "3", allowed_values = ["0", "1", "2", "3", "s", "z", "fast", "g"], docs = "LLVM optimization level used when `llvm_ir_mode` is enabled. Defaults to `3`."),
    attr("llvm_bin_dir", "string", docs = "Optional directory containing matching `clang`, `clang++`, and `llvm-ar` executables for `llvm_ir_mode`.", configurable = False),
    attr("clang", "string", docs = "Path to `clang` when `llvm_ir_mode` is enabled.", configurable = False),
    attr("clangxx", "string", docs = "Path to `clang++` when `llvm_ir_mode` is enabled.", configurable = False),
    attr("python", "string", docs = "Path to `python3` used by the LLVM IR partitioner when `llvm_ir_partitions > 1`.", configurable = False),
]

c_library = target_kind(
    docs = "C and C++ static library provider consumed by native target kinds such as Rust and Zig.",
    attrs = _C_LIBRARY_ATTRS,
    deps = [
        dep("deps", ["c_provider"], "C provider dependencies whose headers and link inputs are propagated."),
        dep("srcs", ["files"], "Targets named in `srcs`, such as a `genrule`, whose files are compiled as sources or read as private headers."),
    ],
    providers = ["c_provider", "llvm_ir_provider", "native_linkable", "apple_linkable", "android_native_library"],
    verbs = [verb("build", ["library"])],
    examples = [
        example(
            "c-library-minimal",
            name = "Minimal C library",
            use_when = "Use this when Zig or another native target needs first-party C headers and a static library.",
        ),
        example(
            "c-library-generated-header",
            name = "C library with a generated header",
            use_when = "Use this when a C library compiles against a header or source file that another target generates.",
        ),
        example(
            "c-library-include-prefix",
            name = "C library headers under an include prefix",
            use_when = "Use this when dependents include a library's public headers under a path other than their directory, with Bazel's `include_prefix` and `strip_include_prefix`, or by workspace path.",
        ),
    ],
    impl = _c_library_impl,
)
