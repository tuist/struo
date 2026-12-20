def _bazel_resolution_round(state):
    selected = _bazel_select_modules(state["root"], state["available"])
    if not selected["missing"]:
        selected["registry_origins"] = {key: origin for key, origin in state.get("origins", {}).items() if key in selected["modules"]}
        lock = state["lock"]
        candidate = _bazel_lock_encode(lock, state["lock_hashes"], lock.get("selectedYankedVersions", {}), lock.get("moduleExtensions", {}), lock.get("facts", {}), lock.get("factsVersions", {}))
        return {"targets": [{"name": state["result"], "kind": "bazel_module_metadata", "attrs": {
            "_phase": "selection", "_selected": selected, "_lock": candidate,
            "_reads": state["reads"], "_lock_path": state["lock_path"], "_lock_expected": state["lock_expected"],
        }}]}
    targets = []
    requested = []
    indices = dict(state["indices"])
    for key in selected["missing"]:
        name, _, version = key.partition("@")
        _bazel_validate_module_name(name)
        if not version:
            _diagnostic_fail("bazel_non_registry_metadata_unsupported", "registries", "Module metadata acquisition for non-registry overrides is not implemented", "Supply registry-backed dependencies for this experimental resolution target")
        override = state["root"]["overrides"].get(name, {})
        registries = [override["registry"]] if override.get("registry") else state["registries"]
        url = None
        for index in range(indices.get(key, 0), len(registries)):
            registry = registries[index].rstrip("/")
            candidate = registry + "/modules/" + name + "/" + version + "/MODULE.bazel"
            if state["lock_hashes"].get(candidate) == "not found":
                continue
            indices[key] = index
            url = candidate
            break
        if url == None:
            _diagnostic_fail("bazel_module_metadata_missing", "registries", "Module metadata was absent from every configured registry: " + key, "Check the dependency version and registries")
        target = state["prefix"] + content_digest(url, "sha256")[:24]
        pin = state["lock_hashes"].get(url)
        if pin != None and (type(pin) != "string" or not _bazel_is_hex(pin, 64)):
            _diagnostic_fail("bazel_registry_hash_invalid", "registries", "Invalid native registry hash for " + key, "Repair MODULE.bazel.lock before resolving")
        targets.append({"name": target, "kind": "bazel_module_metadata", "attrs": {
            "_phase": "metadata",
            "_url": url,
            "_trust": "bazel.registry.v1:" + registry,
            "refresh_identity": state["refresh_identity"],
            "cache_only": state["cache_only"],
        }})
        requested.append({"key": key, "producer": "./" + target, "url": url, "pin": pin})
    return {"targets": targets, "deferred": [defer_graph(
        key = state["prefix"] + "round_" + str(state["round"]),
        after = [request["producer"] for request in requested],
        implementation = "bazel_module_resolution_expand",
        promises = {state["result"]: "bazel_module_metadata"},
        args = dict(state, requested = requested, indices = indices),
        read = {request["producer"]: ["body", "response.json"] for request in requested},
    )]}

def bazel_module_resolution_expand(ctx):
    state = ctx["args"]
    available = dict(state["available"])
    indices = dict(state["indices"])
    hashes = dict(state["lock_hashes"])
    origins = dict(state.get("origins", {}))
    patch_targets = []
    patched = {}
    for request in state["requested"]:
        records = ctx["inputs"][_package_relative(ctx, request["producer"][2:])]
        if state.get("reading_patched_modules"):
            records = [record for record in records if "MODULE.bazel" in record["files"]]
        if len(records) != 1:
            fail("Bazel metadata producer must expose exactly one requested metadata output")
        files = records[0]["files"]
        if state.get("reading_patched_modules"):
            module = _bazel_evaluate_module(files["MODULE.bazel"], evaluate_starlark, state["bazel_version"])
            available[request["key"]] = _bazel_graph_module_defaults(module) if state.get("workspace_graph") else module
            continue
        response = json_decode(files["response.json"])
        if response["status"] == "not_found":
            indices[request["key"]] = indices.get(request["key"], 0) + 1
            hashes[request["url"]] = "not found"
        else:
            digest = content_digest(files["body"], "sha256")
            if request["pin"] != None and digest != request["pin"].lower():
                _diagnostic_fail("bazel_registry_integrity_mismatch", "resolver_inputs", "Bazel module metadata integrity mismatch for " + request["key"], "Restore the pinned registry bytes or explicitly refresh the resolution inputs")
            hashes[request["url"]] = digest
            origins[request["key"]] = {"module_url": request["url"], "module_sha256": digest}
            patch = state.get("module_patches", {}).get(request["key"].partition("@")[0])
            if patch == None:
                module = _bazel_evaluate_module(files["body"], evaluate_starlark, state["bazel_version"])
                available[request["key"]] = _bazel_graph_module_defaults(module) if state.get("workspace_graph") else module
            else:
                name = request["producer"][2:] + "_patched"
                origins[request["key"]].update({"patches": patch["labels"], "patch_strip": patch["strip"], "patch_digests": patch["digests"]})
                patch_targets.append({"name": name, "kind": "bazel_module_metadata", "attrs": {
                    "_phase": "patch_module", "_native_tool": state["patch_tool"],
                    "_module_patch": {"module": files["body"], "contents": patch["contents"], "strip": patch["strip"]},
                }})
                patched["./" + name] = {"key": request["key"], "producer": "./" + name}
    next_state = dict(state, available = available, indices = indices, lock_hashes = hashes, origins = origins, round = state["round"] + 1, reading_patched_modules = False)
    if patched:
        return {"targets": patch_targets, "deferred": [defer_graph(
            key = state["prefix"] + "patches_" + str(state["round"]), after = list(patched.keys()),
            implementation = "bazel_module_resolution_expand", promises = {state["result"]: "bazel_module_metadata"},
            args = dict(next_state, requested = list(patched.values()), reading_patched_modules = True),
            read = {producer: ["MODULE.bazel"] for producer in patched},
        )]}
    return _bazel_resolution_round(next_state)

def _bazel_root_module_patch(ctx, root, raw, ignored):
    label = raw
    for prefix in ["@@", "@", "@" + (root.get("repo_name") or root["name"])]:
        if raw.startswith(prefix + "//"):
            label = raw[len(prefix):]
            break
    if label.startswith("//"):
        package, colon, name = label[2:].partition(":")
        if not colon:
            name = package.split("/")[-1]
    else:
        package, name = "", label.removeprefix(":")
    allowed = _BAZEL_VERSION_ALPHANUMERIC + "_./-+"
    if (not name or (not label.startswith("//") and not label.startswith(":") and name.split("/")[-1] == "...") or
        (package and any([part in ["", ".", "..", "..."] for part in package.split("/")])) or
        any([part in ["", ".", ".."] for part in name.split("/")]) or
        any([ch not in allowed for ch in package.elems()]) or any([ch not in allowed + "%" for ch in name.elems()])):
        _diagnostic_fail("bazel_module_patch_label_unsupported", "resolver_inputs", "Expected a main repository patch label, got " + raw, "Use a patch file in a main repository Bazel package")
    if package == "external" or any([package == entry or package.startswith(entry + "/") for entry in ignored]):
        _diagnostic_fail("bazel_module_patch_package_missing", "resolver_inputs", "Bazel patch package is reserved or excluded: " + raw, "Use a patch in an available Bazel package")
    path = _bazel_native_relative((package + "/" if package else "") + name)
    directory = (ctx["label"]["package"] + "/" if ctx["label"]["package"] else "") + (package + "/" if package else "")
    markers = [directory + build for build in ["BUILD.bazel", "BUILD"]]
    if not any([host_file_exists(workspace_root() + "/" + marker, no_follow = True) for marker in markers]):
        _diagnostic_fail("bazel_module_patch_package_missing", "resolver_inputs", "Bazel patch label has no package: " + raw, "Use the label of a patch in an existing package")
    return "@@//" + package + ":" + name, path, markers

def _bazel_module_resolution_resolver(ctx, graph = None):
    attrs = ctx["attr"]
    source = ctx["files"].get("MODULE.bazel")
    if source == None:
        _diagnostic_fail("bazel_module_manifest_required", "srcs", "Bazel module resolution requires MODULE.bazel", "Include MODULE.bazel in srcs or resolver_inputs")
    lock_source = ctx["files"].get("MODULE.bazel.lock")
    lock_path = _package_relative(ctx, "MODULE.bazel.lock")
    if lock_source == None and host_file_exists(lock_path):
        _diagnostic_fail("bazel_lock_input_required", "resolver_inputs", "Existing MODULE.bazel.lock was not supplied to resolution", "Include MODULE.bazel.lock in resolver_inputs")
    lock_expected = {"kind": "absent"} if lock_source == None else {"kind": "sha256", "digest": content_digest(lock_source, "sha256")}
    reads = [
        {"path": _package_relative(ctx, "MODULE.bazel"), "expected": {"kind": "sha256", "digest": content_digest(source, "sha256")}},
        {"path": lock_path, "expected": lock_expected},
    ]
    preimages = ctx.get("configuration_preimages")
    if preimages == None:
        _diagnostic_fail("bazel_configuration_preimage_required", "resolver_inputs", "Bazel lock proposals require original configuration provenance", "Load the target from its workspace manifests")
    for path in sorted(preimages.keys()):
        digest = preimages[path]
        reads.append({"path": path, "expected": {"kind": "absent"} if digest == None else {"kind": "sha256", "digest": digest}})
    version = attrs.get("bazel_version") or "9.3.3"
    root = _bazel_evaluate_module(source, evaluate_starlark, version, is_root = True, ignore_dev = attrs.get("ignore_dev_dependencies", False))
    if graph != None:
        graph = _bazel_graph_prepare_modules(ctx, root, graph)
        root = graph["root"]
    module_patches = {}
    patch_tool = {}
    patch_reads = {}
    patch_snapshots = {}
    patch_bytes = 0
    patch_limit = 4 * 1024 * 1024
    patch_count = 0
    prefix = ctx["label"]["package"] + "/" if ctx["label"]["package"] else ""
    root_dir = workspace_root() + "/" + prefix
    ignored = None
    for name, override in root["overrides"].items():
        patches = override.get("patches", [])
        commands = override.get("patch_cmds", [])
        strip = override.get("patch_strip", 0)
        if type(patches) not in ["list", "tuple"] or any([type(raw) != "string" for raw in patches]) or type(commands) not in ["list", "tuple"]:
            _diagnostic_fail("bazel_module_patch_attributes_invalid", "resolver_inputs", "Invalid Bazel patch attributes for " + name, "Use a sequence of patch label strings")
        if commands or (patches and override["kind"] != "single_version_override"):
            _diagnostic_fail("bazel_module_patches_unsupported", "resolver_inputs", "Only single_version_override with main-repository patch files is supported", "Use single_version_override with patch files instead of patch commands")
        if type(strip) != "int" or strip < 0 or strip > 2147483647:
            _diagnostic_fail("bazel_module_patch_strip_invalid", "resolver_inputs", "Invalid single_version_override patch_strip for " + name, "Use a nonnegative 32-bit integer")
        if not patches:
            continue
        patch_count += len(patches)
        if patch_count > 256:
            _diagnostic_fail("bazel_module_patch_budget_exceeded", "resolver_inputs", "Bazel module overrides exceed the 256 patch limit", "Reduce the number of entries in the ordered patch lists")
        if ignored == None:
            if host_path_exists(root_dir + "REPO.bazel"):
                _diagnostic_fail("bazel_module_patch_package_rules_unsupported", "resolver_inputs", "Module patch package lookup with REPO.bazel is not supported", "Use main repository patch packages without custom REPO.bazel rules")
            ignore_path = root_dir + ".bazelignore"
            ignore_exists = host_file_exists(ignore_path)
            ignore_source = host_file_read(ignore_path) if ignore_exists else ""
            ignored = [line for line in ignore_source.splitlines() if line and not line.startswith("#")]
            if any([entry.startswith("/") or any([part in ["", ".", ".."] for part in entry.split("/")]) for entry in ignored]):
                _diagnostic_fail("bazel_module_patch_package_rules_unsupported", "resolver_inputs", "Module patches require normalized relative paths in .bazelignore", "Use one normalized relative directory per line in .bazelignore")
            reads.append({"path": prefix + ".bazelignore", "expected": {"kind": "sha256", "digest": content_digest(ignore_source, "sha256")} if ignore_exists else {"kind": "absent"}})
            reads.append({"path": prefix + "REPO.bazel", "expected": {"kind": "absent"}})
        tool = graph["tool"] if graph != None else _bazel_graph_tool(ctx)
        if not tool.get("install_base") or not tool.get("bridge"):
            _diagnostic_fail("bazel_module_patch_tool_required", "resolver_inputs", "Bazel module patches require the pinned Bazel 9.3.3 patch engine", "Set STRUO_BAZEL_INSTALL_BASE and STRUO_BAZEL_BRIDGE_CLASSPATH")
        patch_tool = {key: tool[key] for key in ["install_base", "bridge"]}
        labels = []
        contents = []
        digests = {}
        for raw in patches:
            label, path, markers = _bazel_root_module_patch(ctx, root, raw, ignored)
            if not host_file_exists(root_dir + path, no_follow = True) or not host_path_is_within(root_dir + path, root_dir):
                _diagnostic_fail("bazel_module_patch_file_required", "resolver_inputs", "Bazel patch label must identify a contained regular file: " + raw, "Use a regular patch file in the Bazel workspace")
            if path not in patch_snapshots:
                if patch_bytes + host_file_size(root_dir + path) > patch_limit:
                    _diagnostic_fail("bazel_module_patch_budget_exceeded", "resolver_inputs", "Bazel module override patches exceed the 4 MiB aggregate limit", "Reduce the total size of the ordered patch lists")
                content = host_file_read(root_dir + path)
                patch_snapshots[path] = (content, content_digest(content, "sha256"))
            content, digest = patch_snapshots[path]
            patch_bytes += 4 * len(content) + len(label) + 64
            if patch_bytes > patch_limit:
                _diagnostic_fail("bazel_module_patch_budget_exceeded", "resolver_inputs", "Bazel module override patches exceed the 4 MiB aggregate limit", "Reduce the total size of the ordered patch lists")
            contents.append(content)
            labels.append(label)
            digests[path] = digest
            patch_reads[prefix + path] = digest
            for marker in markers:
                marker_path = workspace_root() + "/" + marker
                if host_file_exists(marker_path, no_follow = True):
                    patch_reads[marker] = host_file_sha256(marker_path)
        module_patches[name] = {"labels": labels, "contents": contents, "strip": strip, "digests": digests}
    reads.extend([{"path": path, "expected": {"kind": "sha256", "digest": digest}} for path, digest in sorted(patch_reads.items())])
    lock = json_decode(lock_source) if lock_source else {}
    if lock and lock.get("lockFileVersion") != 28:
        _diagnostic_fail("bazel_lock_format_unsupported", "srcs", "Only native Bazel lock format 28 is supported", "Use a supported lockfile without rewriting an unknown format")
    result = ctx["label"]["name"] + "_selected"
    expanded = _bazel_resolution_round({
        "root": root,
        "available": graph["available"] if graph != None else {},
        "workspace_graph": graph != None,
        "module_patches": module_patches,
        "patch_tool": patch_tool,
        "indices": {},
        "lock": lock,
        "reads": reads,
        "lock_path": lock_path,
        "lock_expected": lock_expected,
        "lock_hashes": lock.get("registryFileHashes") or {},
        "registries": attrs.get("registries") or ["https://bcr.bazel.build"],
        "refresh_identity": attrs.get("refresh_identity") or "initial",
        "cache_only": attrs.get("cache_only", False),
        "bazel_version": version,
        "result": result,
        "prefix": ctx["label"]["name"] + "_metadata_",
        "round": 0,
    })
    if graph != None:
        expanded = _bazel_graph_after_selection(expanded, graph, result)
    return dict(expanded, roots = ["./" + result])

def _bazel_module_resolution_impl(ctx):
    attrs = ctx["attr"]
    phase = attrs.get("_phase", "root")
    if phase == "engine_repo_fetch":
        return _bazel_engine_fetch_repo_impl(ctx)
    if phase == "patch_module":
        patch = attrs["_module_patch"]
        tool = attrs["_native_tool"]
        module = declare_output("original")
        write_path(module, patch["module"])
        inputs = []
        for index, content in enumerate(patch["contents"]):
            path = declare_output("patch-" + str(index))
            write_path(path, content)
            inputs.append(path)
        out = declare_output("MODULE.bazel")
        install = tool["install_base"]
        separator = ";" if host_os() == "windows" else ":"
        run_action(
            argv = [install + "/embedded_tools/jdk/bin/java", "-Xmx128m", "-cp", tool["bridge"] + separator + install + "/A-server.jar", "dev.struo.bazel.PatchModule", module, str(patch["strip"])] + inputs,
            inputs = [module] + inputs, outputs = [out], stdout = out, cacheable = False, inherit_parent_env = False, timeout_ms = 30000,
        )
        return {"label_id": ctx["label"]["id"], "artifact_file": out}
    if phase == "local_source":
        return _bazel_graph_local_source(ctx)
    if phase == "native":
        return _bazel_native_stage_impl(ctx)
    if phase == "native_result":
        out = declare_output("result")
        copy_path(attrs["_native_result_path"], out, kind = "tree")
        write_path(declare_output("repositories.json"), _json_encode({path[len("repos/"):]: source for path, source in attrs.get("_native_trees", {}).items() if path.startswith("repos/")}))
        return {"label_id": ctx["label"]["id"], "artifact_root": out}
    if phase == "metadata":
        out = declare_output("response")
        fetch_response(
            url = attrs["_url"], destination = out,
            trust_identity = attrs["_trust"], refresh_identity = attrs["refresh_identity"],
            max_bytes = 1048576, allow_not_found = True,
            cache_only = attrs.get("cache_only", False),
        )
        return {"label_id": ctx["label"]["id"], "artifact_root": out}
    if phase == "selection":
        out = declare_output("selection.json")
        write_path(out, _json_encode(attrs["_selected"]))
        catalog = declare_output("extension_catalog.json")
        write_path(catalog, _json_encode(_bazel_analysis_extension_catalog(attrs["_selected"])))
        candidate = attrs["_lock"]
        lock = declare_output("MODULE.bazel.lock")
        proposal = declare_output("source_transaction.json")
        write_path(lock, candidate)
        write_path(proposal, _json_encode({
            "reads": attrs["_reads"],
            "updates": [{"destination": attrs["_lock_path"], "expected": attrs["_lock_expected"], "change": {"kind": "output", "path": "MODULE.bazel.lock", "digest": content_digest(candidate, "blake3")}}],
        }))
    else:
        out = ctx["deps"][0]["default_output"]
    return {"label_id": ctx["label"]["id"], "default_output": out, "artifact_file": out}

bazel_module_resolution = target_kind(
    docs = "Experimental graph-owned selection of declared registry MODULE dependencies. Acquires module metadata in deferred rounds without invoking Bazel and emits selection.json, extension_catalog.json, a candidate MODULE.bazel.lock and a guarded source_transaction.json for explicit struo edit sources application. The catalog derives native extension and direct repository-rule identities without evaluating them. Repository overrides and injections fail explicitly. Does not yet inject Bazel built-ins, check yanked versions, evaluate extensions, acquire source repositories or replace bazel_workspace action analysis.",
    attrs = [
        attr("registries", "list<string>", default = "[\"https://bcr.bazel.build\"]", docs = "Ordered native registry URLs, including absolute file URLs.", configurable = False),
        attr("bazel_version", "string", default = "\"9.3.3\"", docs = "Explicit native semantics version for MODULE evaluation and selection.", configurable = False),
        attr("ignore_dev_dependencies", "bool", default = "false", docs = "Exclude the root module's dev dependencies.", configurable = False),
        attr("refresh_identity", "string", default = "\"initial\"", docs = "Explicit metadata observation generation. Change it to authorize fresh observations.", configurable = False),
        attr("cache_only", "bool", default = "false", docs = "Restore recorded metadata without contacting registries.", configurable = False),
        attr("resolver_inputs", "list<string>", default = "[\"MODULE.bazel\", \"MODULE.bazel.lock\"]", docs = "Native manifest and optional lockfile text consumed by resolution.", configurable = False),
    ],
    resolver = _bazel_module_resolution_resolver,
    impl = _bazel_module_resolution_impl,
    deps = [dep("deps", ["bazel_module_metadata"])],
    providers = ["artifact", "bazel_module_resolution"],
    verbs = [verb("build", ["default", "artifact"])],
    examples = [example("bazel-module-resolution", name = "Bazel module metadata resolution", use_when = "You want to inspect graph-owned registry module selection without native Bazel execution.")],
)

bazel_module_metadata = target_kind(
    docs = "Resolver-generated metadata acquisition or settled-selection stage for bazel_module_resolution.",
    attrs = [
        attr("_phase", "string", default = "\"metadata\"", allowed_values = ["metadata", "selection", "native", "native_result", "local_source", "patch_module", "engine_repo_fetch"], docs = "Resolver-owned graph stage.", configurable = False),
        attr("_engine_repo_spec", "string", default = "\"\"", docs = "Resolver-owned pure-Starlark external repository fetch specification.", configurable = False),
        attr("_module_patch", "map<string,any>", default = "{}", docs = "Resolver-owned verified module text and ordered root patch contents.", configurable = False),
        attr("_native_source", "string", default = "\"\"", docs = "Resolver-owned source tree path.", configurable = False),
        attr("_native_source_host", "bool", default = "false", docs = "Resolver-owned explicit host tool source.", configurable = False),
        attr("_native_repository", "string", default = "\"\"", docs = "Resolver-owned canonical repository identity.", configurable = False),
        attr("_native_result_path", "string", default = "\"\"", docs = "Resolver-owned validated native producer result path.", configurable = False),
        attr("_native_tool", "map<string,string>", default = "{}", docs = "Resolver-owned pinned native evaluation tool paths.", configurable = False),
        attr("_native_tool_env", "map<string,string>", default = "{}", docs = "Resolver-owned native evaluation launcher environment.", configurable = False),
        attr("_native_request", "map<string,any>", default = "{}", docs = "Resolver-owned selected native operation, never native module selection.", configurable = False),
        attr("_native_files", "map<string,string>", default = "{}", docs = "Resolver-owned normalized main-workspace relative destinations and package-relative source paths.", configurable = False),
        attr("_native_trees", "map<string,string>", default = "{}", docs = "Resolver-owned ready-tree relative destinations and producer output paths.", configurable = False),
        attr("_url", "string", docs = "Resolver-owned metadata URL.", configurable = False),
        attr("_trust", "string", docs = "Resolver-owned registry trust identity.", configurable = False),
        attr("_selected", "map<string,any>", default = "{}", docs = "Resolver-owned settled module mapping.", configurable = False),
        attr("_lock", "string", default = "\"\"", docs = "Resolver-owned native lock candidate.", configurable = False),
        attr("_reads", "list<any>", default = "[]", docs = "Resolver-owned exact source and configuration preimages.", configurable = False),
        attr("_lock_path", "string", default = "\"\"", docs = "Workspace-relative native lock destination.", configurable = False),
        attr("_lock_expected", "map<string,string>", default = "{}", docs = "Resolver-owned native lock preimage or explicit absence.", configurable = False),
        attr("refresh_identity", "string", default = "\"initial\"", docs = "Resolver-owned metadata observation generation.", configurable = False),
        attr("cache_only", "bool", default = "false", docs = "Resolver-owned offline acquisition policy.", configurable = False),
    ],
    impl = _bazel_module_resolution_impl,
    deps = [dep("deps", ["artifact"])],
    providers = ["artifact", "bazel_module_metadata"],
    verbs = [verb("build", ["default", "artifact"])],
    examples = [example("bazel-module-resolution", name = "Bazel module metadata resolution", use_when = "You want to inspect graph-owned registry module selection without native Bazel execution.")],
)
