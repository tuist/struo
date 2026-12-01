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
    for request in state["requested"]:
        records = ctx["inputs"][_package_relative(ctx, request["producer"][2:])]
        if len(records) != 1:
            fail("Bazel metadata producer must expose one response tree")
        files = records[0]["files"]
        response = json_decode(files["response.json"])
        if response["status"] == "not_found":
            indices[request["key"]] = indices.get(request["key"], 0) + 1
            hashes[request["url"]] = "not found"
        else:
            digest = content_digest(files["body"], "sha256")
            if request["pin"] != None and digest != request["pin"].lower():
                _diagnostic_fail("bazel_registry_integrity_mismatch", "resolver_inputs", "Bazel module metadata integrity mismatch for " + request["key"], "Restore the pinned registry bytes or explicitly refresh the resolution inputs")
            module = _bazel_evaluate_module(files["body"], evaluate_starlark, state["bazel_version"])
            available[request["key"]] = _bazel_graph_module_defaults(module) if state.get("workspace_graph") else module
            hashes[request["url"]] = digest
            origins[request["key"]] = {"module_url": request["url"], "module_sha256": digest}
    return _bazel_resolution_round(dict(state, available = available, indices = indices, lock_hashes = hashes, origins = origins, round = state["round"] + 1))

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
    for override in root["overrides"].values():
        if override.get("patches") or override.get("patch_cmds"):
            _diagnostic_fail("bazel_module_patches_unsupported", "srcs", "Patched module declarations require a patch evaluation stage", "Remove the override patches before using this experimental resolution target")
    lock = json_decode(lock_source) if lock_source else {}
    if lock and lock.get("lockFileVersion") != 28:
        _diagnostic_fail("bazel_lock_format_unsupported", "srcs", "Only native Bazel lock format 28 is supported", "Use a supported lockfile without rewriting an unknown format")
    result = ctx["label"]["name"] + "_selected"
    expanded = _bazel_resolution_round({
        "root": root,
        "available": graph["available"] if graph != None else {},
        "workspace_graph": graph != None,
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
    capabilities = [capability("build", ["default", "artifact"])],
    examples = [example("bazel-module-resolution", name = "Bazel module metadata resolution", use_when = "You want to inspect graph-owned registry module selection without native Bazel execution.")],
)

bazel_module_metadata = target_kind(
    docs = "Resolver-generated metadata acquisition or settled-selection stage for bazel_module_resolution.",
    attrs = [
        attr("_phase", "string", default = "\"metadata\"", allowed_values = ["metadata", "selection", "native", "native_result", "local_source"], docs = "Resolver-owned graph stage.", configurable = False),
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
    capabilities = [capability("build", ["default", "artifact"])],
    examples = [example("bazel-module-resolution", name = "Bazel module metadata resolution", use_when = "You want to inspect graph-owned registry module selection without native Bazel execution.")],
)
