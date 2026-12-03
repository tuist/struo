def _bazel_registry_source(graph, selected, document, key, canonical, name):
    origin = selected.get("registry_origins", {}).get(key)
    if origin == None:
        fail("Selected Bazel registry module has no observed MODULE origin: " + key)
    module_url = origin["module_url"]
    registry = module_url[:module_url.rfind("/modules/")]
    hashes = graph.get("lock_hashes", {})
    urls = {"source": module_url[:-len("MODULE.bazel")] + "source.json", "registry": registry + "/bazel_registry.json"}
    if hashes.get(urls["source"]) == "not found":
        return {"targets": [], "deferred": [defer_graph(
            key = name + "_absent", after = [], implementation = "bazel_registry_source_missing",
            promises = {name: "bazel_module_metadata"}, args = {"module": key},
        )]}
    targets = []
    requests = {}
    for kind, url in urls.items():
        pin = hashes.get(url)
        if pin == "not found":
            continue
        producer = name + "_" + kind
        targets.append({"name": producer, "kind": "bazel_module_metadata", "attrs": {
            "_phase": "metadata", "_url": url, "_trust": "bazel.registry.v1:" + registry,
            "refresh_identity": graph["attrs"].get("refresh_identity", "initial"), "cache_only": graph["attrs"].get("cache_only", False),
        }})
        requests[kind] = {"producer": "./" + producer, "url": url, "pin": pin}
    return {"targets": targets, "deferred": [defer_graph(
        key = name + "_spec", after = [request["producer"] for request in requests.values()], implementation = "bazel_registry_spec_ready",
        promises = {name: "bazel_module_metadata"}, args = {"graph": graph, "selected": document, "origin": origin, "canonical": canonical, "name": name, "requests": requests},
        read = {request["producer"]: ["body", "response.json"] for request in requests.values()},
    )]}

def bazel_registry_source_missing(ctx):
    _diagnostic_fail("bazel_registry_source_missing", "registries", "Selected registry source is recorded absent: " + ctx["args"]["module"], "Refresh the native lock observations explicitly")

def bazel_registry_spec_ready(ctx):
    state = ctx["args"]
    bodies = {"registry": ""}
    for kind, request in state["requests"].items():
        response = json_decode(_bazel_graph_file(ctx, request["producer"], "response.json"))
        if response["status"] == "not_found":
            if kind == "source":
                _diagnostic_fail("bazel_registry_source_missing", "registries", "Selected Bazel registry has no source.json", "Repair the selected registry module")
            continue
        body = _bazel_graph_file(ctx, request["producer"], "body")
        if request["pin"] != None and content_digest(body, "sha256") != request["pin"].lower():
            _diagnostic_fail("bazel_registry_integrity_mismatch", "registries", "Bazel source or registry metadata integrity mismatch", "Restore the locked registry bytes or explicitly refresh observations")
        bodies[kind] = body
    origin = state["origin"]
    spec = _bazel_registry_archive_spec(state["requests"]["source"]["url"], bodies["source"], bodies["registry"], "9.3.3", origin["module_url"], origin["module_sha256"])
    if origin.get("patches"):
        spec["attributes"]["patches"] = origin["patches"]
        spec["attributes"]["patch_args"] = ["-p" + str(origin["patch_strip"])]
    pins = _bazel_merge_pins(_bazel_http_repo_pins("http_archive", state["canonical"], spec["attributes"]))
    targets = []
    content = {}
    for pin in pins:
        name = state["name"] + "_content_" + pin["algorithm"] + "_" + pin["hex"]
        targets.append({"name": name, "kind": "bazel_repository_content", "attrs": {"urls": pin["urls"], "algorithm": pin["algorithm"], "digest": pin["hex"], "canonical_ids": pin["canonical_ids"]}})
        content["./" + name] = "content_addressable/" + pin["algorithm"] + "/" + pin["hex"]
    return {"targets": targets, "deferred": [defer_graph(
        key = state["name"] + "_content", after = list(content.keys()), implementation = "bazel_registry_content_ready",
        promises = {state["name"]: "bazel_module_metadata"}, args = dict(state, spec_json = _bazel_gson_json(spec), content = content),
        read = {producer: [] for producer in content},
    )]}

def bazel_registry_content_ready(ctx):
    state = ctx["args"]
    trees = {}
    for producer, path in state["content"].items():
        identity = _package_relative(ctx, producer[2:])
        roots = [record["output"] for record in ctx["inputs"][identity] if record["kind"] == "tree" and record["output"].endswith("/repository-cache")]
        if len(roots) != 1:
            fail("Bazel content producer must expose one native cache tree")
        trees["repository-cache/" + path] = roots[0] + "/" + path
    selected = dict(state["selected"], repository_evaluation = {"canonical_name": state["canonical"], "spec_json": state["spec_json"], "patch_digests": state["origin"].get("patch_digests", {})})
    graph = state["graph"]
    return _bazel_native_discovery({
        "prefix": state["name"] + "_native_", "result": state["name"], "round": 0,
        "ready": list(state["content"].keys()), "trees": trees, "files": graph["files"], "tool": graph["tool"],
        "request": {"operation": "repository", "selected": selected, "repository_cache": "repository-cache", "flags": ["--incompatible_autoload_externally="] + _bazel_rc_flags(graph, "repository"), "env": graph["attrs"].get("env", {})},
    })
