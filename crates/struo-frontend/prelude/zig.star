def _zig_attr(ctx, key, default):
    return _configured_attr(ctx, key, default)

def _zig_label_suffix(ctx):
    return _zig_safe_name(ctx["label"]["id"])

def _zig_safe_name(value):
    out = []
    for ch in value.elems():
        code = ord(ch)
        if (code >= ord("a") and code <= ord("z")) or (code >= ord("A") and code <= ord("Z")) or (code >= ord("0") and code <= ord("9")):
            out.append(ch)
        elif ch == "_":
            out.append("_u")
        else:
            out.append("_x" + str(code) + "_")
    return "".join(out)

def _zig_main(ctx, default):
    configured = _zig_attr(ctx, "main", "")
    if configured:
        return _package_relative(ctx, configured)
    if default:
        return _package_relative(ctx, default)
    return ""

def _zig_import_name(ctx):
    return _zig_attr(ctx, "import_name", "") or ctx["label"]["name"]

def _zig_canonical_name(ctx):
    return "struo_" + _zig_label_suffix(ctx)

def _zig_globs(patterns):
    if not patterns:
        return []
    return _file_globs(patterns)

def _zig_path_attr(ctx, key):
    return [_package_relative(ctx, path) for path in _zig_attr(ctx, key, [])]

def _zig_source_inputs(ctx, main):
    inputs = []
    if main:
        inputs.append(main)
    inputs.extend(_zig_globs(ctx["srcs"]))
    inputs.extend(_zig_globs(_zig_attr(ctx, "extra_srcs", [])))
    return _unique(inputs)

def _zig_data_inputs(ctx):
    return _zig_globs(_zig_attr(ctx, "data", []))

def _zig_extra_docs(ctx):
    return _zig_globs(_zig_attr(ctx, "extra_docs", []))

def _zig_csrcs(ctx):
    return _zig_path_attr(ctx, "csrcs")

def _zig_collect_dep_sources(deps):
    inputs = []
    for dep in deps:
        # Builds reach here without the provider check workspace validation does.
        if dep.get("crate_type") and not dep.get("c_provider"):
            _diagnostic_fail(
                "incompatible_dependency_provider",
                "deps",
                "Zig targets cannot link the Rust crate `" + dep["label_id"] + "` because it does not provide a native archive.",
                "Set `llvm_ir_mode` to `partitioned` or `thin_lto` on `" + dep["label_id"] + "`, or remove it from `deps`",
            )
        for path in dep.get("transitive_sources") or []:
            inputs.append(path)
    return _unique(inputs)

def _zig_collect_dep_data(deps):
    inputs = []
    for dep in deps:
        for path in _transitive_list(dep.get("transitive_data")):
            inputs.append(path)
    return _unique(inputs)

def _zig_zig_module_deps(deps):
    out = []
    for dep in deps:
        if dep.get("zig_module"):
            out.append(dep)
        for module in dep.get("zig_modules") or []:
            out.append(module)
    return out

def _zig_direct_c_deps(deps):
    return [dep for dep in deps if dep.get("c_provider")]

def _zig_collect_android_native_libraries(deps, own):
    out = []
    out.extend(own)
    for dep in deps:
        out.extend(dep.get("transitive_android_native_libraries") or [])
        out.extend(dep.get("android_native_libraries") or [])
    return _unique_native_libraries(out)

def _zig_dep_import_name(ctx, dep):
    names = _zig_attr(ctx, "import_names", {})
    label_id = dep.get("label_id") or ""
    if label_id and label_id in names:
        return names[label_id]
    if label_id:
        parts = label_id.split("/")
        short = parts[len(parts) - 1]
        if short in names:
            return names[short]
    import_name = dep.get("import_name") or ""
    if import_name and import_name in names:
        return names[import_name]
    canonical_name = dep.get("canonical_name") or ""
    if canonical_name and canonical_name in names:
        return names[canonical_name]
    return import_name

def _zig_dep_import_keys(dep):
    keys = []
    label_id = dep.get("label_id") or ""
    if label_id:
        keys.append(label_id)
        parts = label_id.split("/")
        keys.append(parts[len(parts) - 1])
    import_name = dep.get("import_name") or ""
    if import_name:
        keys.append(import_name)
    canonical_name = dep.get("canonical_name") or ""
    if canonical_name:
        keys.append(canonical_name)
    return _unique(keys)

def _zig_validate_import_names(ctx, deps):
    names = _zig_attr(ctx, "import_names", {})
    if len(names) == 0:
        return
    for key, value in names.items():
        if not value:
            fail(ctx["label"]["id"] + ": import_names[\"" + key + "\"] must not be empty")
        matches = 0
        for dep in _zig_zig_module_deps(deps):
            if key in _zig_dep_import_keys(dep):
                matches += 1
        if matches == 0:
            fail(ctx["label"]["id"] + ": import_names key `" + key + "` does not match any Zig module dependency")
        if matches > 1:
            fail(ctx["label"]["id"] + ": import_names key `" + key + "` is ambiguous across Zig module dependencies; use a full dependency label")

def _zig_module_context(ctx, main, deps, uses_c_module):
    mappings = []
    seen = {}
    seen_imports = {}
    _zig_validate_import_names(ctx, deps)
    for dep in _zig_zig_module_deps(deps):
        canonical_name = dep.get("canonical_name") or ""
        import_name = _zig_dep_import_name(ctx, dep)
        if not canonical_name or not import_name:
            continue
        seen[canonical_name] = True
        if import_name in seen_imports:
            fail(ctx["label"]["id"] + ": duplicate Zig import name `" + import_name + "`; use import_names to assign unique imports")
        seen_imports[import_name] = True
        mappings.append({
            "import_name": import_name,
            "canonical_name": canonical_name,
        })
    if uses_c_module and "c" not in seen:
        if "c" in seen_imports:
            fail(ctx["label"]["id"] + ": Zig import name `c` conflicts with the generated C module")
        mappings.append({
            "import_name": "c",
            "canonical_name": "c",
        })
    return {
        "import_name": _zig_import_name(ctx),
        "canonical_name": _zig_canonical_name(ctx),
        "main": main,
        "deps": mappings,
        "zigopts": _zig_attr(ctx, "zigopts", []),
    }

def _zig_context_identity(context):
    return context.get("canonical_name") or context.get("main") or ""

def _zig_append_unique_context(out, seen, context):
    identity = _zig_context_identity(context)
    if not identity or identity in seen:
        return
    seen[identity] = True
    out.append(context)

def _zig_transitive_module_contexts(deps):
    out = []
    seen = {}
    for dep in _zig_zig_module_deps(deps):
        context = dep.get("module_context")
        if context != None:
            _zig_append_unique_context(out, seen, context)
        for transitive in dep.get("transitive_module_contexts") or []:
            _zig_append_unique_context(out, seen, transitive)
    return out

def _zig_module_args_for_context(context):
    args = []
    for mapping in context.get("deps") or []:
        args.extend(["--dep", mapping["import_name"] + "=" + mapping["canonical_name"]])
    args.extend(context.get("zigopts") or [])
    args.append("-M" + context["canonical_name"] + "=" + context["main"])
    return args

def _zig_module_args(root_context, dep_contexts, c_module_context):
    args = []
    args.extend(_zig_module_args_for_context(root_context))
    for context in dep_contexts:
        args.extend(_zig_module_args_for_context(context))
    if c_module_context != None:
        args.extend(_zig_module_args_for_context(c_module_context))
    return args

def _zig_target_os(ctx):
    target = _zig_attr(ctx, "target", "")
    if not target:
        return host_os()
    if "windows" in target:
        return "windows"
    if "macos" in target or "darwin" in target:
        return "macos"
    if "linux" in target:
        return "linux"
    return ""

def _zig_target_architecture(ctx):
    target = _zig_attr(ctx, "target", "")
    if not target:
        return _struo_normalize_architecture(host_arch())
    return _struo_normalize_architecture(target.split("-")[0])

def _zig_exe_extension(ctx):
    if _zig_target_os(ctx) == "windows":
        return ".exe"
    return ""

def _zig_object_extension(ctx):
    if _zig_target_os(ctx) == "windows":
        return ".obj"
    return ".o"

def _zig_static_extension(ctx):
    if _zig_target_os(ctx) == "windows":
        return ".lib"
    return ".a"

def _zig_shared_extension(ctx):
    os = _zig_target_os(ctx)
    if os == "windows":
        return ".dll"
    if os == "macos":
        return ".dylib"
    return ".so"

def _zig_lib_prefix(ctx):
    if _zig_target_os(ctx) == "windows":
        return ""
    return "lib"

def _zig_output_name(ctx, kind):
    name = _zig_attr(ctx, "output_name", "") or ctx["label"]["name"]
    if kind == "binary" or kind == "test":
        return name + _zig_exe_extension(ctx)
    if kind == "object":
        return name + _zig_object_extension(ctx)
    if kind == "static":
        return _zig_lib_prefix(ctx) + name + _zig_static_extension(ctx)
    if kind == "shared":
        configured = _zig_attr(ctx, "shared_lib_name", "")
        if configured:
            return configured
        return _zig_lib_prefix(ctx) + name + _zig_shared_extension(ctx)
    return name

def _zig_docs_name(ctx):
    return ctx["label"]["name"] + ".docs"

def _zig_toolchain(ctx):
    configured = _zig_attr(ctx, "zig", "")
    zig = configured if configured else host_which("zig")
    version = host_command([zig, "version"]).strip()
    expected_version = _zig_attr(ctx, "zig_version", "")
    if expected_version and version != expected_version:
        fail(ctx["label"]["id"] + ": Zig compiler version is `" + version + "`, expected `" + expected_version + "`")
    bootstrapped = _zig_tristate_attr(ctx, "bootstrapped")
    return (zig, "struo.zig.v4\x00" + zig + "\x00" + version + "\x00host\x00" + host_os() + "\x00" + host_arch() + "\x00target\x00" + _zig_attr(ctx, "target", "") + "\x00bootstrapped\x00" + str(bootstrapped))

def _zig_tristate_attr(ctx, key):
    value = _zig_attr(ctx, key, -1)
    if value == -1 or value == 0 or value == 1:
        return value
    fail(ctx["label"]["id"] + ": `" + key + "` must be -1, 0, or 1")

def _zig_effective_string_setting(ctx, key, host_key):
    value = _zig_attr(ctx, key, "")
    host_value = _zig_attr(ctx, host_key, "")
    if value and host_value:
        fail(ctx["label"]["id"] + ": set either `" + key + "` or `" + host_key + "`, not both")
    return value or host_value

def _zig_effective_list_setting(ctx, key, host_key):
    values = _zig_attr(ctx, key, [])
    host_values = _zig_attr(ctx, host_key, [])
    if len(values) > 0 and len(host_values) > 0:
        fail(ctx["label"]["id"] + ": set either `" + key + "` or `" + host_key + "`, not both")
    return values if len(values) > 0 else host_values

def _zig_mode_args(ctx):
    optimize = _zig_attr(ctx, "optimize", "")
    mode = _zig_effective_string_setting(ctx, "mode", "host_mode")
    if optimize and mode:
        fail(ctx["label"]["id"] + ": set either `optimize` or `mode`, not both")
    if optimize:
        return ["-O", optimize]
    if not mode:
        return []
    if mode == "auto":
        mode = "debug"
    if mode == "debug":
        return ["-O", "Debug"]
    if mode == "release_safe":
        return ["-O", "ReleaseSafe"]
    if mode == "release_small":
        return ["-O", "ReleaseSmall"]
    if mode == "release_fast":
        return ["-O", "ReleaseFast"]
    fail(ctx["label"]["id"] + ": `mode` must be `auto`, `debug`, `release_safe`, `release_small`, or `release_fast`")

def _zig_history_platform(ctx):
    if _zig_attr(ctx, "target", "") == "native":
        return [host_os(), _struo_normalize_architecture(host_arch())]
    return [_zig_target_os(ctx), _zig_target_architecture(ctx)]

def _zig_action_metadata(ctx):
    target = _zig_attr(ctx, "target", "")
    mode_args = _zig_mode_args(ctx)
    return _action_metadata(platforms = [_action_platform("zig", target)] if target and target != "native" else [], context = [_action_context("zig.optimize", mode_args[1])] if mode_args else [])

def _zig_threaded_args(ctx):
    threaded = _zig_effective_string_setting(ctx, "threaded", "host_threaded")
    if not threaded:
        return []
    if threaded == "multi":
        return ["-fno-single-threaded"]
    if threaded == "single":
        return ["-fsingle-threaded"]
    fail(ctx["label"]["id"] + ": `threaded` must be `multi` or `single`")

def _zig_global_zigopts(ctx):
    return _zig_effective_list_setting(ctx, "zigopt", "host_zigopt")

def _zig_validate_link_configuration(ctx):
    _zig_tristate_attr(ctx, "use_cc_common_link")
    _zig_tristate_attr(ctx, "host_use_cc_common_link")
    _zig_tristate_attr(ctx, "use_standalone_translate_c")

def _zig_target_common_args(ctx):
    args = []
    _zig_validate_link_configuration(ctx)
    target = _zig_attr(ctx, "target", "")
    if target:
        args.extend(["-target", target])
    cpu = _zig_attr(ctx, "cpu", "")
    if cpu:
        args.append("-mcpu=" + cpu)
    args.extend(_zig_mode_args(ctx))
    args.extend(_zig_threaded_args(ctx))
    return args

def _zig_strip_and_zigopts_args(ctx):
    args = []
    if _zig_attr(ctx, "strip", False) or _zig_attr(ctx, "strip_debug_symbols", False):
        args.append("-fstrip")
    args.extend(_zig_global_zigopts(ctx))
    return args

def _zig_compiler_runtime_args(ctx):
    compiler_runtime = _zig_attr(ctx, "compiler_runtime", "default")
    if compiler_runtime == "include":
        return ["-fcompiler-rt"]
    if compiler_runtime == "exclude":
        return ["-fno-compiler-rt"]
    if compiler_runtime != "default":
        fail(ctx["label"]["id"] + ": compiler_runtime must be `default`, `include`, or `exclude`")
    return []

def _zig_common_args(ctx):
    args = ["-fllvm"] + _zig_target_common_args(ctx)
    args.extend(_zig_compiler_runtime_args(ctx))
    args.extend(_zig_strip_and_zigopts_args(ctx))
    return args

def _zig_translate_c_common_args(ctx):
    args = _zig_target_common_args(ctx)
    args.extend(_zig_strip_and_zigopts_args(ctx))
    return args

def _zig_build_env(ctx):
    return {
        "ZIG_GLOBAL_CACHE_DIR": ctx["build_dir"] + "/zig-cache/global",
        "ZIG_LOCAL_CACHE_DIR": ctx["build_dir"] + "/zig-cache/local",
    }

def _zig_host_env(keys):
    env = {}
    for key in keys:
        value = host_env(key)
        if value:
            env[key] = value
    return env

def _zig_run_env(ctx, test_dir = ""):
    env = {}
    if test_dir:
        env["HOME"] = test_dir + "/home"
    for key, value in _zig_host_env(_zig_attr(ctx, "env_inherit", [])).items():
        env[key] = value
    for key, value in _zig_attr(ctx, "env", {}).items():
        env[key] = value
    for key, value in _zig_attr(ctx, "test_env", {}).items():
        env[key] = value
    return env

def _zig_collect_list(deps, prefixed_key, c_key, own):
    out = []
    out.extend(own)
    for dep in deps:
        out.extend(_transitive_list(dep.get(prefixed_key)))
        if dep.get("c_provider"):
            out.extend(_transitive_list(dep.get(c_key)))
    return _unique(out)

def _zig_collect_linkopt_groups(ctx, deps, own):
    transitive = []
    for dep in deps:
        flat = list(dep.get("transitive_c_linkopts") or [])
        if dep.get("c_provider"):
            flat.extend(dep.get("transitive_linkopts") or [])
        transitive.append(_dep_linkopt_groups(dep, flat))
    return _linkopt_groups(ctx["label"]["id"], own, transitive)

def _zig_collect_c_provider(ctx, deps, own_static = [], own_dynamic = [], own_linkopts = []):
    linkopt_groups = _zig_collect_linkopt_groups(ctx, deps, own_linkopts)
    return {
        "headers": _zig_collect_list(deps, "transitive_c_headers", "transitive_headers", []),
        "include_dirs": _zig_collect_list(deps, "transitive_c_include_dirs", "transitive_include_dirs", []),
        "quote_include_dirs": _zig_collect_list(deps, "transitive_c_quote_include_dirs", "transitive_quote_include_dirs", []),
        "system_include_dirs": _zig_collect_list(deps, "transitive_c_system_include_dirs", "transitive_system_include_dirs", []),
        "framework_include_dirs": _zig_collect_list(deps, "transitive_c_framework_include_dirs", "transitive_framework_include_dirs", []),
        "defines": _zig_collect_list(deps, "transitive_c_defines", "transitive_defines", []),
        "static_libraries": _zig_collect_list(deps, "transitive_c_static_libraries", "transitive_static_libraries", own_static),
        "dynamic_libraries": _zig_collect_list(deps, "transitive_c_dynamic_libraries", "transitive_dynamic_libraries", own_dynamic),
        "linkopts": _linkopts_of_groups(linkopt_groups),
        "linkopt_groups": linkopt_groups,
        "data": _zig_collect_list(deps, "transitive_c_data", "transitive_data", []),
    }

def _zig_c_provider_has_headers(dep):
    return len(_transitive_list(dep.get("transitive_headers") or dep.get("headers"))) > 0

def _zig_uses_c_module(deps, direct_c_deps):
    if len(direct_c_deps) > 0:
        for dep in direct_c_deps:
            if _zig_c_provider_has_headers(dep):
                return True
    for dep in deps:
        if dep.get("uses_c_module"):
            return True
    return False

def _zig_c_compile_args(cinfo):
    args = []
    for define in cinfo.get("defines") or []:
        args.append("-D" + define)
    for include in cinfo.get("include_dirs") or []:
        args.extend(["-I", include])
    for include in cinfo.get("quote_include_dirs") or []:
        args.extend(["-I", include])
    for include in cinfo.get("system_include_dirs") or []:
        args.extend(["-isystem", include])
    for include in cinfo.get("framework_include_dirs") or []:
        args.extend(["-F", include])
    return args

def _zig_translate_c_compile_args(cinfo):
    args = _zig_c_compile_args(cinfo)
    args.extend(["-I", "."])
    return args

def _zig_c_link_args(cinfo):
    args = []
    args.extend(cinfo.get("linkopts") or [])
    for path in cinfo.get("static_libraries") or []:
        if path:
            args.append(path)
    for path in cinfo.get("dynamic_libraries") or []:
        if path:
            args.append(path)
    return args

def _zig_c_inputs(cinfo):
    inputs = []
    inputs.extend(cinfo.get("headers") or [])
    inputs.extend(cinfo.get("static_libraries") or [])
    inputs.extend(cinfo.get("dynamic_libraries") or [])
    inputs.extend(cinfo.get("data") or [])
    return _unique(inputs)

def _zig_csrc_args(ctx):
    csrcs = _zig_csrcs(ctx)
    copts = _zig_attr(ctx, "copts", [])
    if len(csrcs) == 0 and len(copts) == 0:
        return []
    args = ["-cflags"]
    args.extend(copts)
    args.append("--")
    args.extend(csrcs)
    return args

def _zig_linker_script(ctx):
    linker_script = _zig_attr(ctx, "linker_script", "")
    if not linker_script:
        return ("", [])
    path = _package_relative(ctx, linker_script)
    return (path, ["-T", path])

def _zig_aux_outputs(ctx):
    outputs = []
    args = []
    if _zig_attr(ctx, "emit_asm", False):
        output = declare_output(ctx["label"]["name"] + ".s")
        outputs.append(output)
        args.append("-femit-asm=" + output)
    if _zig_attr(ctx, "emit_llvm_ir", False):
        output = declare_output(ctx["label"]["name"] + ".ll")
        outputs.append(output)
        args.append("-femit-llvm-ir=" + output)
    if _zig_attr(ctx, "emit_llvm_bc", False):
        output = declare_output(ctx["label"]["name"] + ".bc")
        outputs.append(output)
        args.append("-femit-llvm-bc=" + output)
    return (outputs, args)

def _zig_build_root(ctx, default_main):
    direct_zig_deps = _zig_zig_module_deps(ctx["deps"])
    if _zig_attr(ctx, "main", ""):
        main = _zig_main(ctx, default_main)
        direct_c_deps = _zig_direct_c_deps(ctx["deps"])
        uses_c_module = _zig_uses_c_module(ctx["deps"], direct_c_deps)
        return {
            "main": main,
            "root_context": _zig_module_context(ctx, main, ctx["deps"], uses_c_module),
            "dep_contexts": _zig_transitive_module_contexts(ctx["deps"]),
            "direct_sources": _zig_source_inputs(ctx, main),
            "uses_c_module": uses_c_module,
        }
    if len(direct_zig_deps) == 1 and default_main == "":
        dep = direct_zig_deps[0]
        if len(ctx["srcs"]) > 0:
            fail(ctx["label"]["id"] + ": `srcs` cannot be set when `main` is omitted; sources come from the single Zig module dependency")
        if len(_zig_attr(ctx, "extra_srcs", [])) > 0:
            fail(ctx["label"]["id"] + ": `extra_srcs` cannot be set when `main` is omitted; sources come from the single Zig module dependency")
        if len(_zig_attr(ctx, "csrcs", [])) > 0:
            fail(ctx["label"]["id"] + ": `csrcs` cannot be set when `main` is omitted; C sources come from the single Zig module dependency")
        if len(_zig_attr(ctx, "import_names", {})) > 0:
            fail(ctx["label"]["id"] + ": `import_names` has no effect when a single dependency is used as the root module; set `main` to define a module")
        return {
            "main": dep.get("main") or "",
            "root_context": dep.get("module_context"),
            "dep_contexts": dep.get("transitive_module_contexts") or [],
            "direct_sources": [],
            "uses_c_module": dep.get("uses_c_module") or False,
        }
    main = _zig_main(ctx, default_main)
    if not main:
        fail(ctx["label"]["id"] + ": set `main` or provide exactly one Zig module dependency")
    direct_c_deps = _zig_direct_c_deps(ctx["deps"])
    uses_c_module = _zig_uses_c_module(ctx["deps"], direct_c_deps)
    return {
        "main": main,
        "root_context": _zig_module_context(ctx, main, ctx["deps"], uses_c_module),
        "dep_contexts": _zig_transitive_module_contexts(ctx["deps"]),
        "direct_sources": _zig_source_inputs(ctx, main),
        "uses_c_module": uses_c_module,
    }

def _zig_validate_static_emit(ctx):
    if _zig_attr(ctx, "emit_bin", True):
        return
    if _zig_attr(ctx, "emit_asm", False):
        return
    if _zig_attr(ctx, "emit_llvm_ir", False):
        return
    if _zig_attr(ctx, "emit_llvm_bc", False):
        return
    fail(ctx["label"]["id"] + ": at least one emitted output must be enabled")

def _zig_translate_header_source(headers):
    lines = []
    for header in headers:
        lines.append("#include \"" + header + "\"")
    lines.append("")
    return "\n".join(lines)

def _zig_translate_c_action(ctx, cinfo, name_prefix):
    headers = cinfo.get("headers") or []
    if len(headers) == 0:
        return None
    header = declare_output(name_prefix + "_c.h")
    output = declare_output(name_prefix + "_c.zig")
    write_path(header, _zig_translate_header_source(headers))
    standalone = _zig_tristate_attr(ctx, "use_standalone_translate_c") == 1 or _zig_attr(ctx, "translate_c", "")
    if standalone:
        translate_c = _zig_attr(ctx, "translate_c", "") or host_which("translate-c")
        translate_c_identity = _zig_attr(ctx, "translate_c_identity", "")
        args = [header]
        args.extend(_zig_translate_c_common_args(ctx))
        args.extend(_zig_translate_c_compile_args(cinfo))
        args.extend(["-o", output, "--emulate=clang"])
        run_action(
            display_name = "Translate C headers to Zig · " + ctx["label"]["name"],
            source_files = _action_source_files(_unique([header] + _zig_c_inputs(cinfo))),
            argv = [translate_c] + args,
            inputs = _unique([header] + _zig_c_inputs(cinfo)),
            outputs = [output],
            env = _zig_build_env(ctx),
            toolchain_identity = "struo.zig.translate_c.v1\x00" + translate_c + "\x00" + translate_c_identity,
            cacheable = not _zig_has_response_arg(args),
            identifier = ctx["label"]["id"] + ":zig-translate-c:" + name_prefix,
        )
    else:
        zig, identity = _zig_toolchain(ctx)
        args = ["translate-c"]
        args.extend(_zig_translate_c_common_args(ctx))
        args.extend(_zig_translate_c_compile_args(cinfo))
        args.append("-lc")
        args.append(header)
        run_action(
            display_name = "Translate C headers to Zig · " + ctx["label"]["name"],
            source_files = _action_source_files(_unique([header] + _zig_c_inputs(cinfo))),
            argv = [zig] + args,
            inputs = _unique([header] + _zig_c_inputs(cinfo)),
            outputs = [output],
            stdout = output,
            env = _zig_build_env(ctx),
            toolchain_identity = identity + "\x00translate-c",
            cacheable = not _zig_has_response_arg(args),
            identifier = ctx["label"]["id"] + ":zig-translate-c:" + name_prefix,
        )
    return {
        "import_name": "c",
        "canonical_name": "c",
        "main": output,
        "deps": [],
        "zigopts": [],
    }

def _zig_compile_args(ctx, command, output, root, c_module_context, cinfo, emit_bin, aux_args):
    args = []
    if command == "test":
        args.append("--test-no-exec")
    args.extend(_zig_common_args(ctx))
    if command == "test" and _zig_attr(ctx, "coverage_per_test", False):
        args.extend(["-fllvm", "-fno-strip"])
    args.extend(_zig_c_compile_args(cinfo))
    args.extend(_zig_module_args(root["root_context"], root["dep_contexts"], c_module_context))
    test_runner = _zig_attr(ctx, "test_runner", "")
    if command == "test" and test_runner:
        args.extend(["--test-runner", _package_relative(ctx, test_runner)])
    args.extend(_zig_csrc_args(ctx))
    linker_script, linker_args = _zig_linker_script(ctx)
    args.extend(linker_args)
    if emit_bin and output:
        args.append("-femit-bin=" + output)
    elif not emit_bin:
        args.append("-fno-emit-bin")
    args.extend(aux_args)
    args.extend(_zig_attr(ctx, "linkopts", []))
    args.extend(_zig_c_link_args(cinfo))
    return args

def _zig_docs_args(ctx, command, root, c_module_context, cinfo, docs_output):
    args = []
    if command == "test":
        args.append("--test-no-exec")
    args.extend(_zig_common_args(ctx))
    args.extend(_zig_c_compile_args(cinfo))
    args.extend(_zig_module_args(root["root_context"], root["dep_contexts"], c_module_context))
    args.extend(_zig_csrc_args(ctx))
    linker_script, linker_args = _zig_linker_script(ctx)
    args.extend(linker_args)
    args.extend(_zig_attr(ctx, "linkopts", []))
    args.extend(_zig_c_link_args(cinfo))
    args.extend(["-femit-docs=" + docs_output, "-fno-emit-bin", "-fno-emit-implib"])
    return args

def _zig_compile_inputs(ctx, root, c_module_context, cinfo):
    inputs = []
    inputs.extend(root["direct_sources"])
    inputs.extend(_zig_collect_dep_sources(ctx["deps"]))
    inputs.extend(_zig_csrcs(ctx))
    inputs.extend(_zig_c_inputs(cinfo))
    test_runner = _zig_attr(ctx, "test_runner", "")
    if test_runner:
        inputs.append(_package_relative(ctx, test_runner))
    linker_script, linker_args = _zig_linker_script(ctx)
    if linker_script:
        inputs.append(linker_script)
    if c_module_context != None:
        inputs.append(c_module_context["main"])
    return _unique(inputs)

def _zig_has_response_arg(argv, start = 0):
    for i in range(start, len(argv)):
        if argv[i].startswith("@"):
            return True
    return False

def _zig_compile_cacheable(argv):
    if "-fno-llvm" in argv or "-fno-strip" in argv:
        return False
    for arg in argv:
        if arg.startswith("-M"):
            return False
        if arg == "-fstrip":
            return not _zig_has_response_arg(argv, start = 2)
    return False

def _zig_docs_action(ctx, command, root, c_module_context, cinfo, inputs, zig, identity):
    docs_output = declare_output(_zig_docs_name(ctx))
    docs_command = command
    command_prefix = []
    if command == "build-lib-dynamic":
        docs_command = "build-lib"
        command_prefix = ["-dynamic"]
    argv = [zig] + [docs_command] + command_prefix + _zig_docs_args(ctx, docs_command, root, c_module_context, cinfo, docs_output)
    run_action(
        display_name = "Generate Zig documentation · " + ctx["label"]["name"],
        source_files = _action_source_files(_unique(inputs + _zig_extra_docs(ctx))),
        argv = argv,
        inputs = _unique(inputs + _zig_extra_docs(ctx)),
        outputs = [docs_output],
        env = _zig_build_env(ctx),
        toolchain_identity = identity + "\x00zig-docs",
        cacheable = _zig_compile_cacheable(argv),
        identifier = ctx["label"]["id"] + ":zig-docs",
    )
    return docs_output

def _zig_llvm_ir_opt_level(ctx):
    optimize = _zig_attr(ctx, "optimize", "")
    if optimize == "Debug":
        return "0"
    if optimize == "ReleaseSmall":
        return "z"
    if optimize in ("ReleaseFast", "ReleaseSafe"):
        return "3"
    mode = _zig_effective_string_setting(ctx, "mode", "host_mode")
    if mode == "debug":
        return "0"
    if mode == "release_small":
        return "z"
    return "3"

def _zig_llvm_ir_compile(ctx, kind, root, c_module_context, cinfo, primary_output, zig, zig_identity, inputs, llvm_ir_mode):
    opt_level = _zig_llvm_ir_opt_level(ctx)
    req_partitions = _zig_attr(ctx, "llvm_ir_partitions", 16)
    partitions = 1 if llvm_ir_mode == "cc_codegen" else (req_partitions if req_partitions > 0 else 16)
    uses_cxx = False
    for dep in ctx["deps"]:
        if dep.get("llvm_ir_uses_cxx"):
            uses_cxx = True
            break
    needs_link = kind in ("binary", "shared")
    needs_ar = kind == "static"
    tc = _llvm_ir_toolchain(
        ctx,
        needs_cxx = uses_cxx,
        needs_lld = needs_link,
        needs_python = partitions > 1,
        needs_ar = needs_ar,
    )
    env = _zig_build_env(ctx)

    raw_bc = declare_output("llvm_ir/" + _zig_safe_name(ctx["label"]["name"]) + ".raw.bc")
    zig_cmd = "build-exe" if kind == "binary" else "build-obj"
    emit_args = [zig, zig_cmd]
    emit_args.extend(_zig_common_args(ctx))
    if not _zig_attr(ctx, "cpu", "") and not _zig_attr(ctx, "target", ""):
        emit_args.append("-mcpu=baseline")
    emit_args.extend(["-fllvm", "-fPIC", "-fno-emit-bin", "--verbose-llvm-bc=" + raw_bc])
    if kind == "binary":
        emit_args.append("-lc")
    emit_args.extend(_zig_c_compile_args(cinfo))
    emit_args.extend(_zig_module_args(root["root_context"], root["dep_contexts"], c_module_context))
    emit_args.extend(_zig_csrc_args(ctx))

    run_action(
        display_name = "Emit Zig raw LLVM bitcode · " + ctx["label"]["name"],
        history = _action_history(ctx, "zig", "emit-raw-bc", [zig_cmd] + _zig_history_platform(ctx)),
        presentation = _zig_action_metadata(ctx),
        source_files = _action_source_files(inputs),
        argv = emit_args,
        inputs = inputs,
        outputs = [raw_bc],
        env = env,
        toolchain_identity = zig_identity,
        cacheable = _zig_compile_cacheable(emit_args),
        identifier = ctx["label"]["id"] + ":zig-emit-raw-bc",
    )

    unit_prefix = _llvm_ir_safe_name(ctx["label"]["id"])
    shards = _llvm_ir_partition_module(ctx, raw_bc, True, partitions, unit_prefix, tc, env, source_files = inputs)
    zig_extra_flags = []
    if opt_level != "0":
        zig_extra_flags.extend(["-Xclang", "-fmerge-functions", "-fdebug-info-for-profiling"])
    if _zig_target_architecture(ctx) in ("riscv32", "riscv32be", "riscv64", "riscv64be"):
        zig_extra_flags.extend(["-mllvm", "-enable-machine-outliner=never"])

    prelink_mode = "thin_lto" if llvm_ir_mode == "thin_lto" else "partitioned"
    own_units, shard_objs = _llvm_ir_prelink_shards(
        ctx,
        shards,
        opt_level,
        prelink_mode,
        tc,
        env,
        extra_flags = zig_extra_flags,
        backend_flags = zig_extra_flags,
        gc_sections = True,
        source_files = inputs,
    )

    dep_units, replaced_map = _llvm_ir_collect_deps(ctx["deps"], own_units)
    replaced_archives = list(replaced_map.keys())
    replaces_archive = ""

    if kind == "static":
        if primary_output:
            run_action(
                display_name = "Archive Zig library · " + ctx["label"]["name"],
                resources = {"memory_bytes": 512 * 1024 * 1024},
                source_files = _action_source_files(shard_objs),
                argv = [tc["ar"], "crs", primary_output] + shard_objs,
                inputs = shard_objs,
                outputs = [primary_output],
                clean_paths = [primary_output],
                depends_on_prior_actions = False,
                env = env,
                toolchain_identity = tc["identity"],
                identifier = ctx["label"]["id"] + ":zig-llvm-archive",
            )
            if llvm_ir_mode == "thin_lto":
                replaces_archive = primary_output
                if replaces_archive not in replaced_archives:
                    replaced_archives.append(replaces_archive)
    else:
        raw_static = cinfo["static_libraries"]
        non_lto_static = [lib for lib in raw_static if lib and lib not in replaced_map]
        dynamic_libs = cinfo["dynamic_libraries"]
        linkopts = list(_zig_attr(ctx, "linkopts", [])) + list(cinfo["linkopts"])
        if kind == "shared":
            linkopts = ["-shared"] + linkopts
            if host_os() != "macos" and host_os() != "windows" and primary_output:
                linkopts.append("-Wl,-soname," + _basename(primary_output))
        if host_os() == "linux":
            for sys_flag in ("-lpthread", "-ldl", "-lm"):
                if sys_flag not in linkopts:
                    linkopts.append(sys_flag)

        if llvm_ir_mode == "thin_lto":
            _llvm_ir_thinlto_link(
                ctx,
                dep_units,
                non_lto_static,
                dynamic_libs,
                linkopts,
                primary_output,
                opt_level,
                True,
                "safe",
                tc,
                env,
                uses_cxx,
            )
        else:
            driver = tc["clangxx"] if (uses_cxx and tc.get("clangxx")) else tc["clang"]
            linker_flags = _llvm_ir_linker_flags(tc, True, "safe")
            link_inputs = _unique(shard_objs + non_lto_static + dynamic_libs)
            run_action(
                display_name = "Link Zig target · " + ctx["label"]["name"],
                resources = {"memory_bytes": 1024 * 1024 * 1024},
                presentation = _action_metadata(context = [_action_context("llvm.stage", "link")]),
                source_files = _action_source_files(shard_objs),
                argv = [driver] + linker_flags + shard_objs + non_lto_static + dynamic_libs + linkopts + ["-o", primary_output],
                inputs = link_inputs,
                outputs = [primary_output],
                depends_on_prior_actions = False,
                env = env,
                toolchain_identity = tc["identity"],
                identifier = ctx["label"]["id"] + ":zig-llvm-link",
            )

    return {
        "llvm_ir_provider": len(dep_units) > 0,
        "llvm_ir_units": own_units,
        "transitive_llvm_ir_units": dep_units,
        "llvm_ir_replaces_archive": replaces_archive,
        "transitive_llvm_ir_replaced_archives": replaced_archives,
        "llvm_ir_uses_cxx": uses_cxx,
    }

def _zig_compile(ctx, kind, default_main, command, provider_kind):
    if kind == "static":
        _zig_validate_static_emit(ctx)
    root = _zig_build_root(ctx, default_main)
    cinfo = _zig_collect_c_provider(ctx, ctx["deps"])
    c_module_context = _zig_translate_c_action(ctx, cinfo, "c") if root["uses_c_module"] else None
    primary_output = ""
    emit_bin = True
    if kind == "static":
        emit_bin = _zig_attr(ctx, "emit_bin", True)
    if emit_bin:
        primary_output = declare_output(_zig_output_name(ctx, kind))
    aux_outputs, aux_args = _zig_aux_outputs(ctx)
    zig, identity = _zig_toolchain(ctx)
    inputs = _zig_compile_inputs(ctx, root, c_module_context, cinfo)
    llvm_ir_mode = _zig_attr(ctx, "llvm_ir_mode", "")
    llvm_fields = {}
    if llvm_ir_mode in ("thin_lto", "partitioned", "cc_codegen") and kind in ("binary", "static", "shared"):
        llvm_fields = _zig_llvm_ir_compile(ctx, kind, root, c_module_context, cinfo, primary_output, zig, identity, inputs, llvm_ir_mode)
    else:
        compile_command = command
        command_prefix = []
        if command == "build-lib-dynamic":
            compile_command = "build-lib"
            command_prefix = ["-dynamic"]
        argv = [zig] + [compile_command] + command_prefix + _zig_compile_args(ctx, compile_command, primary_output, root, c_module_context, cinfo, emit_bin, aux_args)
        if kind == "shared" and primary_output:
            argv.append("-fsoname=" + _basename(primary_output))
        run_action(
            display_name = "Compile Zig target · " + ctx["label"]["name"],
            history = _action_history(ctx, "zig", "compile", [command] + _zig_history_platform(ctx)),
            presentation = _zig_action_metadata(ctx),
            source_files = _action_source_files(inputs),
            argv = argv,
            inputs = inputs,
            outputs = ([primary_output] if primary_output else []) + aux_outputs,
            env = _zig_build_env(ctx),
            toolchain_identity = identity,
            cacheable = _zig_compile_cacheable(argv),
            identifier = ctx["label"]["id"] + ":zig-" + command,
        )
    provider = _zig_provider(ctx, provider_kind, root, primary_output, cinfo, kind)
    if llvm_fields:
        provider.update(llvm_fields)
    if command != "test" and _zig_attr(ctx, "emit_docs", True):
        provider["zig_docs"] = _zig_docs_action(ctx, command, root, c_module_context, cinfo, inputs, zig, identity)
    if kind == "binary":
        provider["binary"] = primary_output
        provider.update(_struo_executable_fields(
            primary_output,
            runtime_files = provider["transitive_data"],
            os = _struo_normalize_os(_zig_target_os(ctx)),
            architecture = _zig_target_architecture(ctx),
        ))
    if kind == "test":
        provider["test_binary"] = primary_output
    if kind == "static":
        provider["static_library"] = primary_output
        provider["archive"] = primary_output
    if kind == "shared":
        provider["shared_library"] = primary_output
        provider["dylib"] = primary_output
    return provider

def _zig_provider(ctx, provider_kind, root, output, cinfo, output_kind):
    deps = ctx["deps"]
    data = _zig_data_inputs(ctx)
    direct_sources = root["direct_sources"]
    transitive_sources = _unique(direct_sources + _zig_collect_dep_sources(deps))
    transitive_data = _unique(data + _zig_collect_dep_data(deps) + (cinfo.get("data") or []))
    is_module = provider_kind == "zig_library" or provider_kind == "zig_c_library"
    own_static = [output] if output and output_kind == "static" else []
    own_dynamic = [output] if output and output_kind == "shared" else []
    c_provider = _zig_collect_c_provider(ctx, deps, own_static, own_dynamic, _zig_attr(ctx, "linkopts", []))
    android_abi = _zig_attr(ctx, "android_abi", "")
    android_native_libraries = []
    if android_abi:
        for path in own_dynamic:
            android_native_libraries.append({"abi": android_abi, "path": path})
    transitive_android_native_libraries = _zig_collect_android_native_libraries(deps, android_native_libraries)
    provider = {
        "label_id": ctx["label"]["id"],
        "target_kind": provider_kind,
        "import_name": _zig_import_name(ctx),
        "canonical_name": _zig_canonical_name(ctx),
        "main": root["main"],
        "module_context": root["root_context"],
        "transitive_module_contexts": root["dep_contexts"],
        "uses_c_module": root["uses_c_module"],
        "transitive_sources": transitive_sources,
        "transitive_data": transitive_data,
        "affected_inputs": _unique(transitive_sources + transitive_data + _zig_c_inputs(cinfo)),
        "default_output": output,
        "c_provider": output_kind == "static" or output_kind == "shared",
        "static_library": own_static[0] if len(own_static) > 0 else "",
        "static_libraries": own_static,
        "dynamic_libraries": own_dynamic,
        "objects": [],
        "headers": [],
        "include_dirs": [],
        "quote_include_dirs": [],
        "system_include_dirs": [],
        "framework_include_dirs": [],
        "defines": [],
        "copts": [],
        "linkopts": _zig_attr(ctx, "linkopts", []),
        "archive": own_static[0] if len(own_static) > 0 else "",
        "transitive_headers": c_provider["headers"],
        "transitive_include_dirs": c_provider["include_dirs"],
        "transitive_quote_include_dirs": c_provider["quote_include_dirs"],
        "transitive_system_include_dirs": c_provider["system_include_dirs"],
        "transitive_framework_include_dirs": c_provider["framework_include_dirs"],
        "transitive_defines": c_provider["defines"],
        "transitive_static_libraries": c_provider["static_libraries"],
        "transitive_dynamic_libraries": c_provider["dynamic_libraries"],
        "transitive_linkopts": c_provider["linkopts"],
        "transitive_archives": c_provider["static_libraries"],
        "android_abi": android_abi,
        "android_native_libraries": android_native_libraries,
        "transitive_android_native_libraries": transitive_android_native_libraries,
        "transitive_c_headers": c_provider["headers"],
        "transitive_c_include_dirs": c_provider["include_dirs"],
        "transitive_c_quote_include_dirs": c_provider["quote_include_dirs"],
        "transitive_c_system_include_dirs": c_provider["system_include_dirs"],
        "transitive_c_framework_include_dirs": c_provider["framework_include_dirs"],
        "transitive_c_defines": c_provider["defines"],
        "transitive_c_static_libraries": c_provider["static_libraries"],
        "transitive_c_dynamic_libraries": c_provider["dynamic_libraries"],
        "transitive_c_linkopts": c_provider["linkopts"],
        "transitive_linkopt_groups": c_provider["linkopt_groups"],
        "transitive_c_data": c_provider["data"],
    }
    if is_module:
        provider["zig_module"] = True
    return provider

def _zig_library_impl(ctx):
    main = _zig_main(ctx, "")
    if not main:
        fail(ctx["label"]["id"] + ": zig_library requires `main`")
    direct_c_deps = _zig_direct_c_deps(ctx["deps"])
    uses_c_module = _zig_uses_c_module(ctx["deps"], direct_c_deps)
    root = {
        "main": main,
        "root_context": _zig_module_context(ctx, main, ctx["deps"], uses_c_module),
        "dep_contexts": _zig_transitive_module_contexts(ctx["deps"]),
        "direct_sources": _zig_source_inputs(ctx, main),
        "uses_c_module": uses_c_module,
    }
    cinfo = _zig_collect_c_provider(ctx, ctx["deps"])
    return _zig_provider(ctx, "zig_library", root, "", cinfo, "module")

def _zig_generated_library_impl(ctx):
    generator = ctx["deps_by_role"]["generator"][0]["executable"]
    output = declare_output(_zig_attr(ctx, "output_name", "generated.zig"))
    args = _zig_attr(ctx, "args", [])
    if not any(["{output}" in arg for arg in args]):
        _diagnostic_fail("zig_generator_output_required", "args", "Generator arguments must contain {output}", "Add {output} to the generator arguments for the generated module path")
    run_action(
        display_name = "Generate Zig module · " + ctx["label"]["name"],
        argv = [generator["path"]] + [arg.replace("{output}", output) for arg in args],
        inputs = _unique([generator["path"]] + generator["runtime_files"] + _zig_globs(ctx["srcs"])),
        outputs = [output],
        env = _zig_attr(ctx, "env", {}),
        toolchain_identity = "struo.zig.generate.v1",
        identifier = ctx["label"]["id"] + ":zig-generate",
    )
    module_ctx = dict(ctx)
    module_ctx["attr"] = dict(ctx["attr"])
    module_ctx["attr"]["main"] = output
    module_ctx["srcs"] = []
    provider = _zig_library_impl(module_ctx)
    provider["target_kind"] = "zig_generated_library"
    provider["default_output"] = output
    return provider

def _zig_string_literal(value):
    out = ["\""]
    for ch in value.elems():
        code = ord(ch)
        if ch == "\\":
            out.append("\\\\")
        elif ch == "\"":
            out.append("\\\"")
        elif ch == "\n":
            out.append("\\n")
        elif ch == "\r":
            out.append("\\r")
        elif ch == "\t":
            out.append("\\t")
        elif code < 32 or code == 127:
            out.append("\\x" + "0123456789abcdef"[code // 16] + "0123456789abcdef"[code % 16])
        else:
            out.append(ch)
    out.append("\"")
    return "".join(out)

def _zig_option_declaration(name, value, declared_type):
    # Quoted like std.zig.fmtId, so keywords and primitives such as `type`
    # remain valid option names.
    name = "@" + _zig_string_literal(name)
    if value == None:
        if not declared_type.startswith("?"):
            _diagnostic_fail("zig_option_value_required", "option_types", "Zig option `" + name + "` has a type but no value", "Add a value under options, or make option_types[\"" + name + "\"] optional with a leading `?` so it defaults to null")
        return "pub const " + name + ": " + declared_type + " = null;"
    if type(value) == "bool":
        return "pub const " + name + ": " + (declared_type or "bool") + " = " + ("true" if value else "false") + ";"
    if type(value) == "int":
        return "pub const " + name + ": " + (declared_type or "comptime_int") + " = " + str(value) + ";"
    if type(value) == "string":
        return "pub const " + name + ": " + (declared_type or "[]const u8") + " = " + _zig_string_literal(value) + ";"
    if type(value) == "list" and all([type(item) == "string" for item in value]):
        items = ", ".join([_zig_string_literal(item) for item in value])
        return "pub const " + name + ": " + (declared_type or "[]const []const u8") + " = &[_][]const u8{ " + items + " };"
    _diagnostic_fail("zig_option_value_unsupported", "options", "Zig option `" + name + "` has an unsupported value type `" + type(value) + "`", "Use a bool, integer, string, or list of strings, matching Zig's build Options step")

def _zig_options_impl(ctx):
    options = _zig_attr(ctx, "options", {})
    option_types = _zig_attr(ctx, "option_types", {})
    lines = []
    for name in sorted(_unique(list(options.keys()) + list(option_types.keys()))):
        lines.append(_zig_option_declaration(name, options.get(name), option_types.get(name) or ""))
    output = declare_output(_zig_attr(ctx, "output_name", "options.zig"))
    write_path(output, "\n".join(lines) + "\n")
    module_ctx = dict(ctx)
    module_ctx["attr"] = dict(ctx["attr"])
    module_ctx["attr"]["main"] = output
    module_ctx["srcs"] = []
    provider = _zig_library_impl(module_ctx)
    provider["target_kind"] = "zig_options"
    provider["default_output"] = output
    return provider

def _zig_binary_impl(ctx):
    if ctx["verb"] == "run":
        binary = ctx["build_dir"] + "/" + _zig_output_name(ctx, "binary")
        run_dir = ctx["build_dir"] + "/run"
        marker = run_dir + "/run.json"
        log = run_dir + "/stdout.log"
        prepare_path(run_dir, kind = "directory", identifier = ctx["label"]["id"] + ":zig-run-prepare")
        run_action(
            display_name = "Run Zig executable · " + ctx["label"]["name"],
            source_files = _action_source_files(_unique([binary] + _zig_data_inputs(ctx) + _zig_collect_dep_data(ctx["deps"]))),
            argv = [binary] + _zig_attr(ctx, "args", []) + ((ctx.get("run") or {}).get("args") or []),
            inputs = _unique([binary] + _zig_data_inputs(ctx) + _zig_collect_dep_data(ctx["deps"])),
            outputs = [run_dir, log],
            stdout = log,
            stderr = log,
            env = _zig_run_env(ctx),
            toolchain_identity = "struo.zig.run.v1\x00" + binary,
            identifier = ctx["label"]["id"] + ":zig-run",
            cacheable = False,
        )
        write_path(marker, _run_result_json(ctx["label"]["id"]))
        root = _zig_build_root(ctx, "")
        return _zig_provider(ctx, "zig_binary", root, binary, _zig_collect_c_provider(ctx, ctx["deps"]), "binary")
    return _zig_compile(ctx, "binary", "", "build-exe", "zig_binary")

def _zig_static_library_impl(ctx):
    return _zig_compile(ctx, "static", "", "build-lib", "zig_static_library")

def _zig_shared_library_impl(ctx):
    return _zig_compile(ctx, "shared", "", "build-lib-dynamic", "zig_shared_library")

def _zig_configure_impl(ctx):
    output = _zig_attr(ctx, "output", "static")
    if output == "static":
        return _zig_compile(ctx, "static", "", "build-lib", "zig_static_library")
    if output == "shared":
        return _zig_compile(ctx, "shared", "", "build-lib-dynamic", "zig_shared_library")
    fail(ctx["label"]["id"] + ": `output` must be `static` or `shared`")

def _zig_configure_binary_impl(ctx):
    return _zig_binary_impl(ctx)

def _zig_configure_test_impl(ctx):
    return _zig_test_impl(ctx)

def _zig_test_info(ctx, test_binary, results, log, native_results, test_dir):
    labels = _zig_attr(ctx, "labels", [])
    timeout_ms = _zig_attr(ctx, "timeout_ms", None)
    return {
        "schema": "struo.test_info.v1",
        "target": ctx["label"]["id"],
        "runner": {
            "type": "zig_test",
            "display_name": "Zig test",
            "metadata": {},
        },
        "command": {
            "argv": [test_binary] + _zig_attr(ctx, "args", []),
            "env": _zig_run_env(ctx, test_dir),
            "cwd": ".",
        },
        "outputs": {
            "results": results,
            "logs": [log],
            "native_results": [native_results],
            "coverage": [],
        },
        "listing": {
            "supported": False,
            "strategy": "suite",
        },
        "filtering": {
            "case_filtering": "unsupported",
        },
        "sharding": {
            "supported": False,
        },
        "retries": {
            "supported": False,
            "default_attempts": 1,
        },
        "execution": {
            "cacheable": True,
            "timeout_ms": timeout_ms,
            "run_from_workspace_root": True,
        },
        "labels": labels,
        "metadata": {},
    }

def _zig_powershell_argv(script):
    return [host_which("powershell"), "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", script]

def _zig_test_script(ctx, test_binary, results, log, native_results):
    args = [_shell_quote(arg) for arg in _zig_attr(ctx, "args", [])]
    target = _json_string(ctx["label"]["id"])
    case_id = _json_string(ctx["label"]["id"] + "::suite")
    case_name = _json_string(ctx["label"]["name"])
    suite = _json_string(ctx["label"]["id"])
    log_json = _json_string(log)
    native_json = _json_string(native_results)
    return """set +e
{binary} {args} > {log} 2>&1
code=$?
printf '$ %s\\nlog: %s\\nexit: %s\\n' {binary} {log} "$code" > {native_results}
if [ "$code" -eq 0 ]; then
  status=passed
  passed=1
  failed=0
else
  status=failed
  passed=0
  failed=1
fi
printf '{{"schema":"struo.test_results.v1","target":{target},"runner":{{"type":"zig_test","metadata":{{}}}},"status":"%s","summary":{{"total":1,"passed":%s,"failed":%s,"skipped":0,"flaky":0}},"cases":[{{"id":{case_id},"name":{case_name},"suite":{suite},"status":"%s","attempts":[{{"status":"%s"}}],"runner_metadata":{{}}}}],"artifacts":{{"logs":[{log_json}],"native_results":[{native_json}]}}}}\\n' "$status" "$passed" "$failed" "$status" "$status" > {results}
exit "$code"
""".format(
        binary = _shell_quote("./" + test_binary),
        args = " ".join(args),
        log = _shell_quote(log),
        native_results = _shell_quote(native_results),
        target = target,
        case_id = case_id,
        case_name = case_name,
        suite = suite,
        log_json = log_json,
        native_json = native_json,
        results = _shell_quote(results),
    )

def _zig_test_windows_script(ctx, test_binary, results, log, native_results):
    args = [_powershell_quote(arg) for arg in _zig_attr(ctx, "args", [])]
    return """$ErrorActionPreference = 'Continue'
$encoding = New-Object System.Text.UTF8Encoding -ArgumentList $false
& {binary} {args} > {log} 2>&1
$code = $global:LASTEXITCODE
if ($null -eq $code) {{
  if ($?) {{
    $code = 0
  }} else {{
    $code = 1
  }}
}}
if ($code -eq 0) {{
  $status = 'passed'
  $passed = 1
  $failed = 0
}} else {{
  $status = 'failed'
  $passed = 0
  $failed = 1
}}
$native = '$ ' + {binary_display} + [System.Environment]::NewLine + 'log: ' + {log_display} + [System.Environment]::NewLine + 'exit: ' + [string]$code + [System.Environment]::NewLine
[System.IO.File]::WriteAllText({native_results}, $native, $encoding)
$result = [ordered]@{{
  schema = 'struo.test_results.v1'
  target = {target}
  runner = [ordered]@{{
    type = 'zig_test'
    metadata = [ordered]@{{}}
  }}
  status = $status
  summary = [ordered]@{{
    total = 1
    passed = $passed
    failed = $failed
    skipped = 0
    flaky = 0
  }}
  cases = @([ordered]@{{
    id = {case_id}
    name = {case_name}
    suite = {suite}
    status = $status
    attempts = @([ordered]@{{
      status = $status
    }})
    runner_metadata = [ordered]@{{}}
  }})
  artifacts = [ordered]@{{
    logs = @({log_json})
    native_results = @({native_json})
  }}
}}
$json = $result | ConvertTo-Json -Depth 10 -Compress
[System.IO.File]::WriteAllText({results}, $json + [System.Environment]::NewLine, $encoding)
exit $code
""".format(
        binary = _powershell_quote("./" + test_binary),
        args = " ".join(args),
        log = _powershell_quote(log),
        binary_display = _powershell_quote("./" + test_binary),
        log_display = _powershell_quote(log),
        native_results = _powershell_quote(native_results),
        target = _powershell_quote(ctx["label"]["id"]),
        case_id = _powershell_quote(ctx["label"]["id"] + "::suite"),
        case_name = _powershell_quote(ctx["label"]["name"]),
        suite = _powershell_quote(ctx["label"]["id"]),
        log_json = _powershell_quote(log),
        native_json = _powershell_quote(native_results),
        results = _powershell_quote(results),
    )

def _zig_test_impl(ctx):
    test_dir = ctx["build_dir"] + "/test"
    results = test_dir + "/test_results.json"
    log = test_dir + "/zig-test.log"
    native_results = test_dir + "/native_results.txt"
    if ctx["verb"] == "test-discovery" and not _zig_attr(ctx, "coverage_per_test", False):
        fail("Zig test discovery requires coverage_per_test")
    if ctx["verb"] == "metadata":
        test_binary = ctx["build_dir"] + "/" + _zig_output_name(ctx, "test")
        provider = {
            "label_id": ctx["label"]["id"],
            "target_kind": "zig_test",
            "default_output": test_binary,
            "test_binary": test_binary,
        }
        provider["test_info"] = _zig_test_info(ctx, provider["test_binary"], results, log, native_results, test_dir)
        if _zig_attr(ctx, "coverage_per_test", False):
            _zig_coverage_configuration(ctx, provider)
        return provider

    target = _zig_attr(ctx, "target", "")
    if ctx["verb"] == "test" and target:
        fail(ctx["label"]["id"] + ": zig_test execution supports the host target only; remove `target` or run the cross-compiled test binary with a platform runner")

    provider = _zig_compile(ctx, "test", "", "test", "zig_test")
    provider["test_info"] = _zig_test_info(ctx, provider["test_binary"], results, log, native_results, test_dir)
    if _zig_attr(ctx, "coverage_per_test", False):
        tools = _zig_coverage_configuration(ctx, provider)
        if ctx["verb"] in ["test", "test-discovery"]:
            _zig_coverage_actions(ctx, provider, tools)
        return provider
    if ctx["verb"] != "test":
        return provider

    # The test runner writes result artifacts (with pass/fail derived from
    # the exit code) even when the test binary fails, then propagates that
    # exit code. Redirection primitives cannot express "write a failure
    # marker and still fail", so this stays a shell runner, dual-pathed for
    # Windows.
    if host_os() == "windows":
        argv = _zig_powershell_argv(_zig_test_windows_script(ctx, provider["test_binary"], results, log, native_results))
    else:
        argv = [host_which("sh"), "-c", _zig_test_script(ctx, provider["test_binary"], results, log, native_results)]
    run_action(
        display_name = "Run Zig tests · " + ctx["label"]["name"],
        create_dirs = [test_dir],
        source_files = _action_source_files(_unique([provider["test_binary"]] + _zig_data_inputs(ctx) + _zig_collect_dep_data(ctx["deps"]))),
        argv = argv,
        inputs = _unique([provider["test_binary"]] + _zig_data_inputs(ctx) + _zig_collect_dep_data(ctx["deps"])),
        outputs = [test_dir, results, log, native_results],
        env = _zig_run_env(ctx, test_dir),
        toolchain_identity = "struo.zig_test.run.v1\x00" + provider["test_binary"],
        identifier = ctx["label"]["id"] + ":zig-test-run",
    )
    return provider

def _zig_c_library_impl(ctx):
    cinfo = _zig_collect_c_provider(ctx, ctx["deps"])
    c_module_context = _zig_translate_c_action(ctx, cinfo, ctx["label"]["name"])
    if c_module_context == None:
        fail(ctx["label"]["id"] + ": zig_c_library requires at least one C header from deps")
    root = {
        "main": c_module_context["main"],
        "root_context": {
            "import_name": _zig_import_name(ctx),
            "canonical_name": _zig_canonical_name(ctx),
            "main": c_module_context["main"],
            "deps": [],
            "zigopts": _zig_attr(ctx, "zigopts", []),
        },
        "dep_contexts": [],
        "direct_sources": [c_module_context["main"]],
        "uses_c_module": False,
    }
    return _zig_provider(ctx, "zig_c_library", root, c_module_context["main"], cinfo, "module")

_ZIG_MODULE_ATTRS = [
    attr("main", "string", required = True, docs = "Package-relative root Zig module.", configurable = False),
    attr("import_name", "string", docs = "Name used by downstream modules when importing this target. Defaults to the target name.", configurable = False),
    attr("import_names", "map<string, string>", default = "{}", docs = "Map a dependency label, dependency short name, or dependency import name to the local import name used by this target.", configurable = False),
    attr("extra_srcs", "list<string>", default = "[]", docs = "Additional package-relative source or data globs included in dependent compile input digests.", configurable = False),
    attr("data", "list<string>", default = "[]", docs = "Runtime data globs included in provider metadata and dependent run inputs.", configurable = False),
    attr("zigopts", "list<string>", default = "[]", docs = "Additional flags added to this Zig module specification.", configurable = False),
]

_ZIG_BUILD_ATTRS = [
    attr("zig", "string", docs = "Path to the Zig compiler. Defaults to resolving `zig` on PATH.", configurable = False),
    attr("zig_version", "string", docs = "Expected `zig version` output. Analysis fails if the selected compiler reports a different version.", configurable = False),
    attr("bootstrapped", "int", default = "-1", docs = "Compatibility selector for bootstrapped Zig toolchains. Use `zig` to select the compiler path; accepted values are -1, 0, and 1.", configurable = False),
    attr("main", "string", docs = "Package-relative root Zig module. If omitted, deps must contain exactly one Zig module dependency and sources come from that module.", configurable = False),
    attr("import_name", "string", docs = "Name used by downstream modules when importing this target. Defaults to the target name.", configurable = False),
    attr("import_names", "map<string, string>", default = "{}", docs = "Map a dependency label, dependency short name, or dependency import name to the local import name used by this target.", configurable = False),
    attr("extra_srcs", "list<string>", default = "[]", docs = "Additional package-relative source or data globs included in the compile action input digest.", configurable = False),
    attr("extra_docs", "list<string>", default = "[]", docs = "Additional package-relative files included in the documentation action input digest.", configurable = False),
    attr("data", "list<string>", default = "[]", docs = "Runtime data globs included in run or test inputs.", configurable = False),
    attr("target", "string", docs = "Zig target triple passed to `zig -target`. Defaults to the host target.", configurable = False),
    attr("cpu", "string", docs = "Optional Zig processor value passed as `-mcpu=...`.", configurable = False),
    attr("optimize", "string", docs = "Optional Zig optimization mode passed through `-O`, such as `Debug`, `ReleaseSafe`, `ReleaseFast`, or `ReleaseSmall`.", configurable = False),
    attr("mode", "string", docs = "Zig build mode. Accepted values are `auto`, `debug`, `release_safe`, `release_small`, and `release_fast`; maps to `-O`.", configurable = False),
    attr("host_mode", "string", docs = "Struo-compatible alias for `mode` when porting configured host targets. Set either `mode` or `host_mode`.", configurable = False),
    attr("threaded", "string", docs = "`multi` passes `-fno-single-threaded`; `single` passes `-fsingle-threaded`.", configurable = False),
    attr("host_threaded", "string", docs = "Struo-compatible alias for `threaded` when porting configured host targets. Set either `threaded` or `host_threaded`.", configurable = False),
    attr("strip", "bool", default = "false", docs = "Alias for strip_debug_symbols.", configurable = False),
    attr("strip_debug_symbols", "bool", default = "false", docs = "Pass `-fstrip` to remove debug symbols.", configurable = False),
    attr("compiler_runtime", "string", default = "default", docs = "`default`, `include`, or `exclude`; controls `-fcompiler-rt` and `-fno-compiler-rt`.", configurable = False),
    attr("zigopt", "list<string>", default = "[]", docs = "Global Zig flags prepended before module-specific `zigopts`.", configurable = False),
    attr("host_zigopt", "list<string>", default = "[]", docs = "Struo-compatible alias for `zigopt` when porting configured host targets. Set either `zigopt` or `host_zigopt`.", configurable = False),
    attr("zigopts", "list<string>", default = "[]", docs = "Additional flags added to this Zig module specification.", configurable = False),
    attr("linkopts", "list<string>", default = "[]", docs = "Additional linker flags appended after Struo-managed flags.", configurable = False),
    attr("use_cc_common_link", "int", default = "-1", docs = "Compatibility setting for rules that choose a C provider linker path. Struo always consumes C providers through its native provider model. Accepted values are -1, 0, and 1.", configurable = False),
    attr("host_use_cc_common_link", "int", default = "-1", docs = "Host-configuration compatibility setting for C provider linking. Accepted values are -1, 0, and 1.", configurable = False),
    attr("use_standalone_translate_c", "int", default = "-1", docs = "Set to 1 to use a standalone `translate-c` executable instead of `zig translate-c`; set `translate_c` to choose the executable path.", configurable = False),
    attr("translate_c", "string", docs = "Standalone `translate-c` executable used when `use_standalone_translate_c` is 1, or whenever this path is set.", configurable = False),
    attr("translate_c_identity", "string", docs = "Optional stable identity for the standalone `translate-c` executable, such as a version or content digest, folded into translate action cache keys.", configurable = False),
    attr("csrcs", "list<string>", default = "[]", docs = "C source files passed to Zig through `-cflags ... --`.", configurable = False),
    attr("copts", "list<string>", default = "[]", docs = "C compiler flags passed after `-cflags` for csrcs.", configurable = False),
    attr("linker_script", "string", docs = "Package-relative linker script passed as `-T`.", configurable = False),
    attr("emit_asm", "bool", default = "false", docs = "Emit assembly output in addition to the primary output.", configurable = False),
    attr("emit_llvm_ir", "bool", default = "false", docs = "Emit compiler intermediate representation output.", configurable = False),
    attr("emit_llvm_bc", "bool", default = "false", docs = "Emit compiler bitcode output.", configurable = False),
    attr("emit_docs", "bool", default = "true", docs = "Generate documentation alongside non-test compilation. Disable to build only the requested binary or library without a documentation action.", configurable = False),
    attr("output_name", "string", docs = "Output file name without platform extension. Defaults to the target name.", configurable = False),
    attr("llvm_ir_mode", "string", default = "", allowed_values = ["", "thin_lto", "partitioned", "cc_codegen"], docs = "Optional LLVM IR orchestration mode: `thin_lto` partitions Zig raw bitcode into content-stable shards for parallel cached `-O3` pre-link and distributed ThinLTO; `partitioned` compiles shards directly to native objects; `cc_codegen` delegates monolithic raw bitcode to Clang.", configurable = False),
    attr("llvm_ir_partitions", "int", default = "16", docs = "Number of deterministic LLVM IR shards when `llvm_ir_mode` is `thin_lto` or `partitioned`. Set to 1 to disable sharding.", configurable = False),
    attr("llvm_bin_dir", "string", docs = "Optional directory containing matching `clang`, `clang++`, `ld.lld`, and `llvm-ar` executables for `llvm_ir_mode`.", configurable = False),
    attr("clang", "string", docs = "Path to `clang` when `llvm_ir_mode` is enabled.", configurable = False),
    attr("clangxx", "string", docs = "Path to `clang++` when `llvm_ir_mode` is enabled.", configurable = False),
    attr("lld", "string", docs = "Path to `ld.lld` when `llvm_ir_mode` is enabled.", configurable = False),
    attr("archiver", "string", docs = "Path to `llvm-ar` or `ar` when `llvm_ir_mode` is enabled on a static library.", configurable = False),
    attr("python", "string", docs = "Path to `python3` used by the LLVM IR partitioner when `llvm_ir_partitions > 1`.", configurable = False),
]

_ZIG_DEP_EDGE = [dep("deps", ["zig_module", "zig_dependency_set", "c_provider", "llvm_ir_provider"], "Zig modules, imported Zig dependency sets, C providers, and LLVM IR providers consumed by this target.")]

zig_library = target_kind(
    docs = "Zig module provider compiled at the use site by downstream Zig build targets.",
    attrs = _ZIG_MODULE_ATTRS,
    deps = _ZIG_DEP_EDGE,
    providers = ["zig_module"],
    verbs = [verb("build", [])],
    examples = [
        example(
            "zig-library-minimal",
            name = "Minimal Zig library",
            use_when = "Use this when a Zig module should be importable by binaries, static libraries, shared libraries, or tests.",
        ),
    ],
    impl = _zig_library_impl,
)

zig_generated_library = target_kind(
    docs = "Zig module generated by a host executable, compiled at the use site with declared module dependencies.",
    attrs = [a for a in _ZIG_MODULE_ATTRS if a["name"] != "main"] + [
        attr("output_name", "string", default = "generated.zig", docs = "Generated module file name inside the target output directory.", configurable = False),
        attr("args", "list<string>", required = True, docs = "Generator arguments. At least one must contain {output}, replaced with the declared output path. Other paths are workspace-relative.", configurable = False),
        attr("env", "map<string, string>", default = "{}", docs = "Explicit generator environment variables.", configurable = False),
    ],
    deps = _ZIG_DEP_EDGE + [dep("generator", ["struo_executable"], "Host executable that writes the generated module.", min_count = 1, max_count = 1)],
    providers = ["zig_module"],
    verbs = [verb("build", ["default"])],
    examples = [example("zig-generated-library", name = "Generated Zig module", use_when = "Use this when a compiled host tool generates a Zig module imported by another target.")],
    impl = _zig_generated_library_impl,
)

zig_options = target_kind(
    docs = "Zig module of build-time constants, the Struo counterpart of a build.zig Options step (`b.addOptions()`). Downstream modules import it under `import_name`.",
    attrs = [
        attr("import_name", "string", docs = "Name used by downstream modules when importing this module, such as `build_options`. Defaults to the target name.", configurable = False),
        attr("options", "map<string,any>", default = "{}", docs = "Constants to declare. Booleans, integers, strings, and lists of strings map to `bool`, `comptime_int`, `[]const u8`, and `[]const []const u8`.", configurable = False),
        attr("option_types", "map<string, string>", default = "{}", docs = "Zig types overriding the inferred type of an option, such as `u16`. An optional type with a leading `?` and no value declares the option as null.", configurable = False),
        attr("output_name", "string", default = "options.zig", docs = "Generated module file name inside the target output directory.", configurable = False),
    ],
    deps = [],
    providers = ["zig_module"],
    verbs = [verb("build", ["default"])],
    examples = [example("zig-options-minimal", name = "Zig build options module", use_when = "Use this when Zig code imports constants that build.zig declares with addOptions.")],
    source_references = [
        source_reference(
            "Zig",
            "std.Build.Step.Options",
            "https://ziglang.org/documentation/0.16.0/std/#std.Build.Step.Options",
            "Use this to match the declarations Zig's Options step generates for each option type.",
        ),
    ],
    impl = _zig_options_impl,
)

zig_c_library = target_kind(
    docs = "Zig module generated by translating C provider headers with `zig translate-c`.",
    attrs = [
        attr("zig", "string", docs = "Path to the Zig compiler. Defaults to resolving `zig` on PATH.", configurable = False),
        attr("zig_version", "string", docs = "Expected `zig version` output when using `zig translate-c`.", configurable = False),
        attr("import_name", "string", docs = "Name used by downstream modules when importing this target. Defaults to the target name.", configurable = False),
        attr("zigopts", "list<string>", default = "[]", docs = "Additional flags added to this Zig module specification.", configurable = False),
        attr("data", "list<string>", default = "[]", docs = "Runtime data globs included in provider metadata and dependent run inputs.", configurable = False),
        attr("target", "string", docs = "Zig target triple passed to `zig translate-c`.", configurable = False),
        attr("cpu", "string", docs = "Optional Zig processor value passed as `-mcpu=...`.", configurable = False),
        attr("mode", "string", docs = "Zig build mode passed to translation. Accepted values are `auto`, `debug`, `release_safe`, `release_small`, and `release_fast`.", configurable = False),
        attr("host_mode", "string", docs = "Struo-compatible alias for `mode` when porting configured host targets. Set either `mode` or `host_mode`.", configurable = False),
        attr("threaded", "string", docs = "`multi` passes `-fno-single-threaded`; `single` passes `-fsingle-threaded`.", configurable = False),
        attr("host_threaded", "string", docs = "Struo-compatible alias for `threaded` when porting configured host targets. Set either `threaded` or `host_threaded`.", configurable = False),
        attr("strip", "bool", default = "false", docs = "Alias for strip_debug_symbols.", configurable = False),
        attr("strip_debug_symbols", "bool", default = "false", docs = "Pass `-fstrip` to translation.", configurable = False),
        attr("zigopt", "list<string>", default = "[]", docs = "Global Zig flags prepended before module-specific `zigopts`.", configurable = False),
        attr("host_zigopt", "list<string>", default = "[]", docs = "Struo-compatible alias for `zigopt` when porting configured host targets. Set either `zigopt` or `host_zigopt`.", configurable = False),
        attr("use_cc_common_link", "int", default = "-1", docs = "Compatibility setting for rules that choose a C provider linker path. Struo always consumes C providers through its native provider model. Accepted values are -1, 0, and 1.", configurable = False),
        attr("host_use_cc_common_link", "int", default = "-1", docs = "Host-configuration compatibility setting for C provider linking. Accepted values are -1, 0, and 1.", configurable = False),
        attr("use_standalone_translate_c", "int", default = "-1", docs = "Set to 1 to use a standalone `translate-c` executable instead of `zig translate-c`; set `translate_c` to choose the executable path.", configurable = False),
        attr("translate_c", "string", docs = "Standalone `translate-c` executable used when `use_standalone_translate_c` is 1, or whenever this path is set.", configurable = False),
        attr("translate_c_identity", "string", docs = "Optional stable identity for the standalone `translate-c` executable, such as a version or content digest, folded into translate action cache keys.", configurable = False),
        attr("bootstrapped", "int", default = "-1", docs = "Compatibility selector for bootstrapped Zig toolchains. Use `zig` to select the compiler path; accepted values are -1, 0, and 1.", configurable = False),
    ],
    deps = [dep("deps", ["c_provider"], "C provider dependencies whose headers are translated and whose link inputs are propagated.")],
    providers = ["zig_module"],
    verbs = [verb("build", ["source"])],
    examples = [
        example(
            "zig-c-library-with-c-provider",
            name = "Zig C library from C provider",
            use_when = "Use this when Zig code should import translated C declarations from a C provider dependency.",
        ),
    ],
    impl = _zig_c_library_impl,
)

zig_binary = target_kind(
    docs = "Zig executable compiled with `zig build-exe` from a root module, Zig module deps, and C provider deps.",
    attrs = _ZIG_BUILD_ATTRS + [
        attr("env", "map<string, string>", default = "{}", docs = "Environment variables passed to the binary during `struo run`.", configurable = False),
        attr("args", "list<string>", default = "[]", docs = "Arguments passed to the binary during `struo run`.", configurable = False),
    ],
    deps = _ZIG_DEP_EDGE,
    providers = ["zig_binary", "struo_executable"],
    verbs = [
        verb("build", ["binary", "asm", "llvm_ir", "llvm_bc", "zig_docs"]),
        verb("run", ["default"], ["binary"]),
    ],
    examples = [
        example(
            "zig-binary-with-library",
            name = "Zig binary with a module dependency",
            use_when = "Use this when a Zig executable imports first-party Zig modules.",
        ),
    ],
    impl = _zig_binary_impl,
)

zig_static_library = target_kind(
    docs = "Zig static library compiled with `zig build-lib`.",
    attrs = _ZIG_BUILD_ATTRS + [
        attr("emit_bin", "bool", default = "true", docs = "Emit the static library. Disable only when another emitted output is enabled.", configurable = False),
    ],
    deps = _ZIG_DEP_EDGE,
    providers = ["zig_static_library", "c_provider", "llvm_ir_provider", "native_linkable", "apple_linkable"],
    verbs = [verb("build", ["static_library", "asm", "llvm_ir", "llvm_bc", "zig_docs"])],
    examples = [
        example(
            "zig-static-library-minimal",
            name = "Minimal Zig static library",
            use_when = "Use this when Zig code should produce a static library for native linkers.",
        ),
    ],
    impl = _zig_static_library_impl,
)

zig_shared_library = target_kind(
    docs = "Zig shared library compiled with `zig build-lib -dynamic`.",
    attrs = _ZIG_BUILD_ATTRS + [
        attr("shared_lib_name", "string", docs = "Exact shared library output file name. Defaults to the platform library name for the target.", configurable = False),
        attr("android_abi", "string", docs = "Android Application Binary Interface directory for Android packaging, such as `arm64-v8a`.", configurable = False),
    ],
    deps = _ZIG_DEP_EDGE,
    providers = ["zig_shared_library", "c_provider", "native_linkable", "android_native_library"],
    verbs = [verb("build", ["shared_library", "asm", "llvm_ir", "llvm_bc", "zig_docs"])],
    examples = [
        example(
            "zig-shared-library-minimal",
            name = "Minimal Zig shared library",
            use_when = "Use this when Zig code should produce a shared library for native linkers or Android packaging.",
        ),
    ],
    impl = _zig_shared_library_impl,
)

zig_configure = target_kind(
    docs = "Struo-native configured Zig library target. Configuration is declared on this target instead of using a transition wrapper.",
    attrs = _ZIG_BUILD_ATTRS + [
        attr("output", "string", default = "static", docs = "`static` compiles with `zig build-lib`; `shared` compiles with `zig build-lib -dynamic`.", configurable = False),
        attr("emit_bin", "bool", default = "true", docs = "Emit the static library when `output` is `static`. Disable only when another emitted output is enabled.", configurable = False),
        attr("shared_lib_name", "string", docs = "Exact shared library output file name when `output` is `shared`. Defaults to the platform library name for the target.", configurable = False),
        attr("android_abi", "string", docs = "Android Application Binary Interface directory for shared library packaging, such as `arm64-v8a`.", configurable = False),
    ],
    deps = _ZIG_DEP_EDGE,
    providers = ["zig_static_library", "zig_shared_library", "c_provider", "native_linkable", "apple_linkable", "android_native_library"],
    verbs = [verb("build", ["static_library", "shared_library", "asm", "llvm_ir", "llvm_bc", "zig_docs"])],
    examples = [
        example(
            "zig-configure-library-minimal",
            name = "Configured Zig library",
            use_when = "Use this when a library target needs Struo-native Zig configuration attributes such as mode, threading, or Zig compiler version.",
        ),
    ],
    impl = _zig_configure_impl,
)

zig_configure_binary = target_kind(
    docs = "Struo-native configured Zig executable target. Configuration is declared on this target instead of using a transition wrapper.",
    attrs = _ZIG_BUILD_ATTRS + [
        attr("env", "map<string, string>", default = "{}", docs = "Environment variables passed to the binary during `struo run`.", configurable = False),
        attr("args", "list<string>", default = "[]", docs = "Arguments passed to the binary during `struo run`.", configurable = False),
    ],
    deps = _ZIG_DEP_EDGE,
    providers = ["zig_binary"],
    verbs = [
        verb("build", ["binary", "asm", "llvm_ir", "llvm_bc", "zig_docs"]),
        verb("run", ["default"], ["binary"]),
    ],
    examples = [
        example(
            "zig-configure-binary-minimal",
            name = "Configured Zig binary",
            use_when = "Use this when an executable target needs Struo-native Zig configuration attributes such as mode, threading, or Zig compiler version.",
        ),
    ],
    impl = _zig_configure_binary_impl,
)

zig_test = target_kind(
    docs = "Zig test target compiled with `zig test --test-no-exec` and run through Struo's generic test verb.",
    attrs = _ZIG_BUILD_ATTRS + [
        attr("coverage_per_test", "bool", default = "false", docs = "Measure the complete native invocation as one atomic coverage unit.", configurable = False),
        attr("coverage_sources", "list<string>", default = "[]", docs = "Product source globs required in the native coverage report.", configurable = False),
        attr("kcov", "string", default = "kcov", docs = "Native coverage collector executable; complete observations require kcov 43.", configurable = False),
        attr("env", "map<string, string>", default = "{}", docs = "Environment variables passed to the Zig test binary.", configurable = False),
        attr("env_inherit", "list<string>", default = "[]", docs = "Environment variable names inherited from the host for test execution.", configurable = False),
        attr("args", "list<string>", default = "[]", docs = "Arguments passed to the compiled Zig test binary.", configurable = False),
        attr("test_env", "map<string, string>", default = "{}", docs = "Struo-compatible alias for additional test execution environment variables.", configurable = False),
        attr("test_runner", "string", docs = "Package-relative Zig file passed as `--test-runner`.", configurable = False),
        attr("labels", "list<string>", default = "[]", docs = "Labels exposed through struo_test_info for test discovery.", configurable = True),
        attr("timeout_ms", "int", docs = "Optional test timeout in milliseconds.", configurable = False),
    ],
    deps = _ZIG_DEP_EDGE,
    providers = ["zig_test", "struo_test_info"],
    verbs = [
        verb("build", ["binary", "asm", "llvm_ir", "llvm_bc"]),
        verb("test", ["default", "test_results", "logs"], ["binary"]),
        verb("test-discovery", ["test_inventory"]),
    ],
    examples = [
        example(
            "zig-test-minimal",
            name = "Minimal Zig test",
            use_when = "Use this when a Zig module should run tests through Struo's generic test verb.",
        ),
    ],
    impl = _zig_test_impl,
)

zig_configure_test = target_kind(
    docs = "Struo-native configured Zig test target. Configuration is declared on this target instead of using a transition wrapper.",
    attrs = _ZIG_BUILD_ATTRS + [
        attr("coverage_per_test", "bool", default = "false", docs = "Measure the complete native invocation as one atomic coverage unit.", configurable = False),
        attr("coverage_sources", "list<string>", default = "[]", docs = "Product source globs required in the native coverage report.", configurable = False),
        attr("kcov", "string", default = "kcov", docs = "Native coverage collector executable; complete observations require kcov 43.", configurable = False),
        attr("env", "map<string, string>", default = "{}", docs = "Environment variables passed to the Zig test binary.", configurable = False),
        attr("env_inherit", "list<string>", default = "[]", docs = "Environment variable names inherited from the host for test execution.", configurable = False),
        attr("args", "list<string>", default = "[]", docs = "Arguments passed to the compiled Zig test binary.", configurable = False),
        attr("test_env", "map<string, string>", default = "{}", docs = "Struo-compatible alias for additional test execution environment variables.", configurable = False),
        attr("test_runner", "string", docs = "Package-relative Zig file passed as `--test-runner`.", configurable = False),
        attr("labels", "list<string>", default = "[]", docs = "Labels exposed through struo_test_info for test discovery.", configurable = True),
        attr("timeout_ms", "int", docs = "Optional test timeout in milliseconds.", configurable = False),
    ],
    deps = _ZIG_DEP_EDGE,
    providers = ["zig_test", "struo_test_info"],
    verbs = [
        verb("build", ["binary", "asm", "llvm_ir", "llvm_bc"]),
        verb("test", ["default", "test_results", "logs"], ["binary"]),
        verb("test-discovery", ["test_inventory"]),
    ],
    examples = [
        example(
            "zig-configure-test-minimal",
            name = "Configured Zig test",
            use_when = "Use this when a Zig test needs Struo-native Zig configuration attributes such as mode, threading, or Zig compiler version.",
        ),
    ],
    impl = _zig_configure_test_impl,
)
