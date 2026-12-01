def _bazel_native_relative(path):
    if not path or path.startswith("/") or "\\" in path or any([part in ["", ".", ".."] for part in path.split("/")]):
        fail("Bazel native staged path must be a normalized relative path: " + path)
    return path

def _bazel_native_record(ctx, producer):
    identity = _package_relative(ctx, producer[2:]) if producer.startswith("./") else producer
    records = [record for record in ctx["inputs"][identity] if record["kind"] == "tree" and record["output"].endswith("/result") and "outcome.json" in record["files"]]
    if len(records) != 1:
        fail("Bazel native producer must expose exactly one result tree")
    record = records[0]
    outcome = json_decode(record["files"]["outcome.json"])
    code = outcome.get("exit_code")
    if outcome.get("format") != 1 or type(code) != "int" or outcome.get("status") != ("complete" if code == 0 else "error"):
        fail("Bazel native producer has an invalid completion record")
    return record, outcome

def _bazel_native_promises(state):
    lower = state.get("lower")
    return {lower["target"]: _bazel_kind_for_rule(lower["rule"]["kind"])} if lower else {state["result"]: "bazel_module_metadata"}

def _bazel_native_discovery(state):
    stage = state["prefix"] + str(state["round"])
    files = ["outcome.json", "stdout.txt"] + (["configured-outputs.json"] if state.get("lower") else [])
    return {"targets": [{"name": stage, "kind": "bazel_module_metadata", "deps": state["ready"], "srcs": sorted(state["files"].values()), "attrs": {
        "_phase": "native", "_native_tool": {key: value for key, value in state["tool"].items() if key != "env"},
        "_native_tool_env": state["tool"].get("env", {}), "_native_request": state["request"],
        "_native_files": state["files"], "_native_trees": state["trees"],
    }}], "deferred": [defer_graph(
        key = stage + "_complete", after = ["./" + stage],
        implementation = "bazel_native_discovery_expand", promises = _bazel_native_promises(state),
        args = dict(state, stage = stage), read = {"./" + stage: files},
    )]}

def bazel_native_discovery_expand(ctx):
    state = ctx["args"]
    record, outcome = _bazel_native_record(ctx, _package_relative(ctx, state["stage"]))
    if outcome["exit_code"] == 0:
        if state["request"]["operation"] == "aquery":
            document = json_decode(record["files"]["stdout.txt"])
            if type(document) != "dict" or any([type(document.get(key, [])) != "list" for key in ["actions", "artifacts", "pathFragments", "depSetOfFiles"]]):
                fail("Bazel aquery did not return a native action graph")
        result = {"targets": [{"name": state["result"], "kind": "bazel_module_metadata", "deps": ["./" + state["stage"]], "attrs": {
            "_phase": "native_result", "_native_result_path": record["output"], "_native_trees": state["trees"],
        }}]}
        if state.get("lower"):
            return _bazel_graph_prepare_lowering(state, record, result)
        return result
    waiting = {}
    repositories = state["request"]["selected"]["repositories"]
    for demand in outcome.get("repositories", []):
        name = demand["canonical_name"]
        repository = repositories.get(name)
        if repository == None:
            matches = [producer for unique, producer in state["request"]["selected"].get("extension_producers", {}).items() if name.startswith(unique + "+")]
            if matches != [demand.get("producer")]:
                fail("Bazel native demand has an unknown extension producer binding")
            waiting[name] = matches[0]
            continue
        if repository.get("producer") != demand.get("producer"):
            fail("Bazel native demand has an unknown producer binding")
        if repository["state"] != "pending":
            fail("Bazel native demand names a repository already ready")
        waiting[name] = repository["producer"]
    if not waiting:
        fail("native Bazel failed with exit code " + str(outcome["exit_code"]) + "; inspect the producer's stderr.txt")
    producers = sorted({producer: True for producer in waiting.values()}.keys())
    return {"deferred": [defer_graph(
        key = state["prefix"] + "sources_" + str(state["round"]), after = producers,
        implementation = "bazel_native_repositories_ready", promises = _bazel_native_promises(state),
        args = dict(state, waiting = waiting), read = {producer: ["outcome.json", "stdout.txt", "extension.json"] for producer in producers},
    )]}

def _bazel_native_extension_ready(selected, projection, repository, producer):
    matches = [entry for entry in selected["extensions"] if entry["unique_name"] == projection.get("unique_name")]
    if len(matches) != 1 or matches[0].get("calls"):
        fail("Bazel repository result has an unknown regular extension")
    expected = matches[0]
    if {key: value for key, value in expected.items() if key != "repositories"} != {key: value for key, value in projection.items() if key != "repositories"}:
        fail("Bazel repository result changed its extension declaration")
    names = projection["repositories"]
    if not all([name in names for name in expected["repositories"]]) or len(names) != len({name: True for name in names}):
        fail("Bazel repository result dropped or duplicated extension repositories")
    repositories = dict(selected["repositories"])
    prefix, separator, _ = producer.rpartition("_repository_")
    if not separator or repository not in [projection["unique_name"] + "+" + name for name in names]:
        fail("Bazel repository result has inconsistent extension ownership")
    for name in names:
        _bazel_analysis_repository_name(name)
        canonical = projection["unique_name"] + "+" + name
        binding = prefix + "_repository_" + content_digest(canonical, "sha256")[:24]
        if canonical in repositories and repositories[canonical]["producer"] != binding:
            fail("Bazel repository result changed an existing producer")
        if canonical not in repositories:
            repositories[canonical] = {"state": "pending", "producer": binding}
    return dict(selected, repositories = repositories, extensions = [projection if entry["unique_name"] == projection["unique_name"] else entry for entry in selected["extensions"]])

def bazel_native_repositories_ready(ctx):
    state = ctx["args"]
    selected = state["request"]["selected"]
    repositories = dict(selected["repositories"])
    trees = dict(state["trees"])
    ready = {producer: True for producer in state["ready"]}
    for name, producer in state["waiting"].items():
        record, outcome = _bazel_native_record(ctx, producer)
        if name not in state["request"]["selected"]["repositories"]:
            if outcome["exit_code"] != 0:
                fail("Bazel extension producer did not complete")
            evaluated = json_decode(record["files"]["stdout.txt"])
            matches = [entry for entry in selected["extensions"] if entry["unique_name"] == evaluated.get("unique_name")]
            if len(matches) != 1 or selected.get("extension_producers", {}).get(matches[0]["unique_name"]) != producer:
                fail("Bazel extension result changed its producer binding")
            projection = dict(matches[0], repositories = sorted(evaluated["generatedRepoSpecs"].keys()))
            prefix, separator, _ = producer.rpartition("_extension_")
            if not separator:
                fail("Bazel extension producer has an invalid identity")
            binding = prefix + "_repository_" + content_digest(name, "sha256")[:24]
            selected = _bazel_native_extension_ready(dict(selected, repositories = repositories), projection, name, binding)
            repositories = dict(selected["repositories"])
            continue
        if outcome["exit_code"] != 0 or outcome.get("repository") != name:
            fail("Bazel repository producer did not complete its declared repository: " + name)
        projection = json_decode(record["files"].get("extension.json", "null"))
        if projection != None:
            selected = _bazel_native_extension_ready(dict(selected, repositories = repositories), projection, name, producer)
            repositories = dict(selected["repositories"])
        root = _bazel_native_relative("repos/" + name)
        trees[root] = record["output"] + "/repository"
        repositories[name] = {"state": "ready", "root": root, "producer": producer}
        ready[producer] = True
    selected = dict(selected, repositories = repositories)
    return _bazel_native_discovery(dict(state, request = dict(state["request"], selected = selected), trees = trees, ready = sorted(ready.keys()), round = state["round"] + 1))

def _bazel_native_stage_impl(ctx):
    attrs = ctx["attr"]
    tool = attrs["_native_tool"]
    operation = attrs["_native_request"]
    destinations = list(attrs.get("_native_files", {}).keys())
    for tree in sorted(attrs.get("_native_trees", {}).keys()):
        for destination in destinations:
            if tree == destination or tree.startswith(destination + "/") or destination.startswith(tree + "/"):
                _diagnostic_fail("bazel_native_workspace_collision", "resolver_inputs", "Bazel repository staging overlaps a main source or repository tree: " + tree + " and " + destination, "Move the conflicting main source out of the repository staging namespace")
        destinations.append(tree)
    workspace = declare_output("workspace")
    staging = ctx["scratch_dir"] + "/workspace"
    prepare_path(staging, kind = "remove")
    prefix = ctx["label"]["package"] + "/" if ctx["label"]["package"] else ""
    for destination, source in sorted(attrs.get("_native_files", {}).items()):
        path = staging + "/" + _bazel_native_relative(destination)
        copy_path(prefix + _bazel_native_relative(source), path)
    for destination, source in sorted(attrs.get("_native_trees", {}).items()):
        path = staging + "/" + _bazel_native_relative(destination)
        copy_path(source, path, kind = "tree")
    copy_path(staging, workspace, kind = "tree")
    selected = declare_output("selected.json")
    write_path(selected, _json_encode(operation["selected"]))
    request = declare_output("request.json")
    write_path(request, _json_encode({
        "install_base": tool["install_base"],
        "bridge": tool["bridge"],
        "workspace": workspace_root() + "/" + workspace,
        "selected_graph": workspace_root() + "/" + selected,
        "operation": operation["operation"],
        "expression": operation.get("expression", ""),
        "flags": operation.get("flags", []),
        "client_env": operation.get("env", {}),
        "repository_cache": operation.get("repository_cache", ""),
    }))
    archive = declare_output("result.zip")
    receipt = declare_output("receipt.json")
    launch_env = dict(operation.get("env", {}))
    launch_env.update(attrs.get("_native_tool_env", {}))
    run_action(
        argv = [tool["python"], tool["driver"], workspace_root() + "/" + request, "-"],
        inputs = [workspace, selected, request], outputs = [archive, receipt],
        stdout = archive, stderr = receipt,
        sandbox = "read-only-workspace", network = "deny",
        cacheable = False, inherit_parent_env = False,
        env = launch_env,
        resources = {"memory_bytes": 768 * 1024 * 1024, "cpu_slots": 2},
        identifier = ctx["label"]["id"] + ":native",
    )
    result = declare_output("result")
    extract_archive(source = archive, destination = result, format = "zip")
    return {"label_id": ctx["label"]["id"], "artifact_root": result}
