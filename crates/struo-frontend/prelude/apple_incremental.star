def _apple_incremental_action(ctx, attrs, swiftc, action):
    if not local_execution_state_enabled() or host_os() != "linux" or attrs.get("explicit_modules"):
        return action
    if not action.get("identifier", "").startswith("swift_module_compile_"):
        return action
    argv = action["argv"]
    unsupported = ["-wmo", "-whole-module-optimization", "-Owholemodule", "-O", "-Osize", "-Ounchecked", "-import-objc-header", "-import-underlying-module", "-emit-clang-header-min-access", "-load-plugin-library", "-load-plugin-executable", "-profile-coverage-mapping"]
    if any([flag in argv for flag in unsupported]) or "release" in (ctx.get("configuration", {}).get("tokens") or []):
        return action
    for flag in argv:
        if flag in ["-incremental", "-module-cache-path", "-disable-incremental-file-hashing"] or flag.startswith("@"):
            fail(ctx["label"]["id"] + ": unmanaged Swift incremental, module-cache or response-file flags conflict with local execution state")
    if len([arg for arg in argv if arg == "-output-file-map"]) != 1:
        return action
    sources = (action.get("source_files") or {}).get("_struo_workspace_source_files") or []
    objects = [path for path in action["outputs"] if path.endswith(".o")]
    if not sources or len(sources) != len(objects):
        return action
    outputs = {path: _basename(path) for path in action["outputs"]}
    if len(_unique(outputs.values())) != len(outputs):
        fail("Swift incremental outputs must have distinct file names")
    dependencies = [path for path in action["inputs"] if path not in sources]
    state = local_execution_state(
        namespace = "swift.incremental.v1",
        key = [ctx["label"]["id"], action["identifier"]],
        compatibility = {
            "compiler": _apple_module_toolchain_identity(swiftc),
            "argv": argv,
            "env": action.get("env") or {},
            "sources": sources,
            "outputs": outputs,
        },
        compatibility_inputs = dependencies,
        timestamp_inputs = sources,
        estimated_growth_bytes = 256 * 1024 * 1024,
        outputs = outputs,
    )
    paths = {output: state["path"] + "/" + name for output, name in outputs.items()}
    file_map = {"": {"swift-dependencies": state["path"] + "/build.swiftdeps"}}
    for index in range(len(sources)):
        file_map[sources[index]] = {
            "object": paths[objects[index]],
            "swift-dependencies": state["path"] + "/source-" + str(index) + ".swiftdeps",
        }
    map_index = argv.index("-output-file-map") + 1
    output_map = argv[map_index] + ".incremental.json"
    write_path(output_map, _json_encode(file_map))
    argv = [paths.get(arg, arg) for arg in argv]
    argv[map_index] = output_map
    action["argv"] = argv + ["-incremental", "-module-cache-path", state["path"]]
    action["inputs"] = _unique(action["inputs"] + [output_map])
    action["local_state"] = state
    return action
