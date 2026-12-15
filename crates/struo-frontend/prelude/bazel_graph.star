def _bazel_dependency_inventories(ctx, actions, repositories, outputs = []):
    selected = {}
    for action in actions + [{"inputs": outputs}]:
        owner = action.get("owner") or ""
        if owner.startswith("@@") and not owner.startswith("@@//"):
            selected[owner[2:].partition("//")[0]] = True
        for path in action["inputs"] + action.get("outputs", []):
            if path.startswith("external/"):
                selected[path[len("external/"):].partition("/")[0]] = True
            elif path.startswith("bazel-out/"):
                parts = path.split("/")
                if len(parts) > 4 and parts[2] in ["bin", "genfiles", "testlogs"] and parts[3] == "external":
                    selected[parts[4]] = True
    records = [_dependency_inventory_record(ctx, "bazel.v1")]
    for name in sorted(selected.keys()):
        record = repositories.get(name)
        records.append(record if record != None else _dependency_inventory_record(ctx, "bazel.v1", complete = False))
    return records

def _bazel_graph_tool(ctx):
    tool = dict(ctx["attr"].get("native_tool") or {})
    for key, variable in [("install_base", "STRUO_BAZEL_INSTALL_BASE"), ("bridge", "STRUO_BAZEL_BRIDGE_CLASSPATH"), ("driver", "STRUO_BAZEL_DRIVER"), ("python", "STRUO_BAZEL_PYTHON")]:
        if not tool.get(key):
            tool[key] = host_env(variable) or ""
    tool["env"] = ctx["attr"].get("native_tool_env", {})
    return tool

def _bazel_require_graph_tool(tool):
    if not all([tool.get(key) for key in ["install_base", "bridge", "driver", "python"]]):
        _diagnostic_fail("bazel_analysis_tool_required", "native_tool", "Graph-owned Bazel analysis requires the pinned Bazel 9.3.3 analysis tool", "Configure native_tool with install_base, bridge, driver and python; native dependency selection is never a fallback")

def _bazel_graph_module_defaults(module):
    if module["name"] == "bazel_tools" or any([dep["name"] == "bazel_tools" for dep in module["deps"]]):
        return module
    return dict(module, deps = module["deps"] + [{"name": "bazel_tools", "version": "", "repo_name": "bazel_tools", "max_compatibility_level": -1}])

def _bazel_graph_local_path(path):
    if not path or path.startswith("/") or "\\" in path:
        _diagnostic_fail("bazel_local_module_path_unsupported", "resolver_inputs", "Local Bazel modules must stay inside their workspace package", "Use a package-relative local_path_override")
    parts = []
    for part in path.split("/"):
        if part == "..":
            if not parts:
                _diagnostic_fail("bazel_local_module_path_unsupported", "resolver_inputs", "Local Bazel module escapes its workspace package", "Use a package-relative local_path_override")
            parts.pop()
        elif part and part != ".":
            parts.append(part)
    return "/".join(parts)

def _bazel_graph_prepare_modules(ctx, root, graph):
    root = _bazel_graph_module_defaults(root)
    available = {}
    sources = {}
    overrides = dict(root["overrides"])
    if root["name"] != "bazel_tools" and "bazel_tools" not in overrides:
        _bazel_require_graph_tool(graph["tool"])
        path = graph["tool"]["install_base"] + "/embedded_tools"
        source = host_file_read(path + "/MODULE.bazel")
        available["bazel_tools@"] = _bazel_graph_module_defaults(_bazel_evaluate_module(source, evaluate_starlark, "9.3.3"))
        sources["bazel_tools@"] = {"path": path, "host": True}
        overrides["bazel_tools"] = {"kind": "local_path_override", "module_name": "bazel_tools", "path": path}
    for name, override in root["overrides"].items():
        if override["kind"] != "local_path_override":
            continue
        path = _bazel_graph_local_path(override["path"])
        manifest = (path + "/" if path else "") + "MODULE.bazel"
        source = ctx["files"].get(manifest)
        if source == None:
            _diagnostic_fail("bazel_local_module_input_required", "resolver_inputs", "Local Bazel module declaration was not supplied: " + manifest, "Include the local MODULE.bazel in resolver_inputs")
        available[name + "@"] = _bazel_graph_module_defaults(_bazel_evaluate_module(source, evaluate_starlark, "9.3.3"))
        sources[name + "@"] = {"path": _package_relative(ctx, path) if path else (ctx["label"]["package"] or "."), "host": False}
    return dict(graph, root = dict(root, overrides = overrides), available = available, sources = sources)

def _bazel_graph_resolver(ctx):
    tool = _bazel_graph_tool(ctx)
    attrs = ctx["attr"]
    for flag in attrs.get("native_flags", []):
        name, separator, value = flag.partition("=")
        if name not in ["--host_platform", "--platforms", "--cpu", "--compilation_mode", "--repo_env", "--action_env"] or not separator or not value:
            _diagnostic_fail("bazel_native_configuration_flag_unsupported", "native_flags", "Graph-owned Bazel analysis accepts only explicit configuration flags, not output protocol overrides", "Use --host_platform, --platforms, --cpu, --compilation_mode, --repo_env or --action_env with =value")
    rc = ctx["files"].get(".bazelrc")
    if rc == None:
        package = ctx["label"]["package"]
        path = workspace_root() + "/" + (package + "/" if package else "") + ".bazelrc"
        rc = host_file_read(path) if host_file_exists(path) else ""
    rc = _bazel_rc_read(rc)
    files = {path: path for path in ctx["files"]}
    prefix = ctx["label"]["package"] + "/" if ctx["label"]["package"] else ""
    excluded = [directory + "/**" for directory in [".git", ".struo", "bazel-bin", "bazel-out", "bazel-testlogs"]]
    for path in glob(["**/*"], exclude = excluded, symlinks = "reject"):
        relative = path[len(prefix):]
        files[relative] = relative
    lock = json_decode(ctx["files"].get("MODULE.bazel.lock", "{}"))
    graph = {"tool": tool, "attrs": attrs, "rc": rc, "files": files, "name": ctx["label"]["name"], "package": ctx["label"]["package"], "lock_hashes": lock.get("registryFileHashes", {}), "lock_json": ctx["files"].get("MODULE.bazel.lock", "{}")}
    expanded = _bazel_module_resolution_resolver(ctx, graph = graph)
    return dict(expanded, roots = ["./" + graph["name"] + "_ready"], attrs = {"_bazel_resolved": True, "_default_test_roots": [graph["name"] + "_ready"]})

def _bazel_graph_after_selection(expanded, graph, result):
    deferred = list(expanded.get("deferred", []))
    deferred.append(defer_graph(
        key = graph["name"] + "_workspace_selection", after = ["./" + result],
        implementation = "bazel_workspace_selection_ready",
        promises = {graph["name"] + "_ready": "bazel_resolved_graph"},
        selectors = {"bz_": "./" + graph["name"] + "_ready"},
        args = graph, read = {"./" + result: ["selection.json"]},
    ))
    return dict(expanded, deferred = deferred)

def _bazel_graph_file(ctx, producer, name):
    identity = _package_relative(ctx, producer[2:]) if producer.startswith("./") else producer
    matches = [record["files"][name] for record in ctx["inputs"][identity] if name in record.get("files", {})]
    if len(matches) != 1:
        fail("Bazel graph producer must expose exactly one " + name)
    return matches[0]

def _bazel_graph_source_name(graph, canonical):
    return graph["name"] + "_repository_" + content_digest(canonical, "sha256")[:24]

def _bazel_graph_native_context(graph, document, catalog):
    return dict(document,
        extension_lockfile_json = graph["lock_json"],
        extension_producers = {entry["unique_name"]: "./" + graph["name"] + "_extension_" + content_digest(entry["unique_name"], "sha256")[:24] for entry in catalog if not entry["calls"]},
    )

def bazel_workspace_selection_ready(ctx):
    graph = ctx["args"]
    _bazel_require_graph_tool(graph["tool"])
    selected = json_decode(_bazel_graph_file(ctx, "./" + graph["name"] + "_selected", "selection.json"))
    catalog = _bazel_analysis_extension_catalog(selected)
    catalog = [entry if entry["calls"] else dict(entry, repositories = sorted({name: True for usage in entry["usages"] for name in usage["imports"].values()}.keys())) for entry in catalog]
    records = _bazel_analysis_module_records(selected)
    inventory_repositories = {}
    for key, module in records.items():
        if key == "<root>":
            continue
        origin = selected.get("registry_origins", {}).get(key)
        source = graph["sources"].get(key)
        if origin != None:
            identity = _json_encode([_dependency_inventory_url(origin["module_url"]), origin["module_sha256"], origin.get("patch_digests", {})])
        elif source != None:
            identity = "local:" + source["path"]
        else:
            continue
        inventory_repositories[module["canonical_name"]] = _dependency_inventory_record(ctx, "bazel.v1", "bazel", module["name"], module["version"], source = identity)
    repositories = {module["canonical_name"]: {"state": "pending", "producer": "./" + _bazel_graph_source_name(graph, module["canonical_name"])} for key, module in records.items() if key != "<root>"}
    for entry in catalog:
        for internal in entry["repositories"]:
            canonical = entry["unique_name"] + "+" + internal
            repositories[canonical] = {"state": "pending", "producer": "./" + _bazel_graph_source_name(graph, canonical)}
    document = _bazel_graph_native_context(graph, _bazel_selected_analysis_input(selected, repositories, catalog), catalog)
    targets = []
    deferred = []
    for key, module in records.items():
        if key == "<root>":
            continue
        canonical = module["canonical_name"]
        name = _bazel_graph_source_name(graph, canonical)
        source = graph["sources"].get(key)
        if source == None:
            acquisition = _bazel_registry_source(graph, selected, document, key, canonical, name)
            targets.extend(acquisition["targets"])
            deferred.extend(acquisition["deferred"])
            continue
        relative = source["path"][len(graph["package"]) + 1:] if graph["package"] else source["path"]
        targets.append({"name": name, "kind": "bazel_module_metadata", "srcs": [] if source["host"] else [relative + "/**/*"], "attrs": {
            "_phase": "local_source", "_native_source": source["path"], "_native_source_host": source["host"], "_native_repository": canonical,
        }})
    for entry in catalog:
        if not entry["calls"]:
            name = graph["name"] + "_extension_" + content_digest(entry["unique_name"], "sha256")[:24]
            discovery = _bazel_native_discovery({
                "prefix": name + "_native_", "result": name + "_evaluation", "round": 0, "ready": [], "trees": {}, "files": graph["files"], "tool": graph["tool"],
                "request": {"operation": "extension", "expression": entry["unique_name"], "selected": document, "flags": ["--incompatible_autoload_externally="] + _bazel_rc_flags(graph, "extension"), "env": graph["attrs"].get("env", {})},
            })
            targets.extend(discovery["targets"])
            deferred.extend(discovery["deferred"])
            deferred.append(defer_graph(
                key = name + "_repositories", after = ["./" + name + "_evaluation"], implementation = "bazel_workspace_extension_ready",
                promises = dict({_bazel_graph_source_name(graph, entry["unique_name"] + "+" + internal): "bazel_module_metadata" for internal in entry["repositories"]}, **{name: "bazel_module_metadata"}),
                args = {"graph": graph, "selected": selected, "repositories": repositories, "catalog": catalog, "extension": name},
                read = {"./" + name + "_evaluation": ["outcome.json", "stdout.txt"]},
            ))
            continue
        for call in entry["calls"]:
            canonical = entry["unique_name"] + "+" + call["values"]["name"]
            name = _bazel_graph_source_name(graph, canonical)
            deferred.append(defer_graph(
                key = name + "_requested", after = [], implementation = "bazel_workspace_repository_requested",
                promises = {name: "bazel_module_metadata"},
                args = {"graph": graph, "selected": selected, "repositories": repositories, "catalog": catalog, "canonical": canonical, "name": name, "attributes_json": _bazel_gson_json(_bazel_encode_repo_attribute(call["values"]))},
            ))
    name = graph["name"] + "_query"
    discovery = _bazel_native_discovery({
        "prefix": name + "_", "result": name, "round": 0, "ready": [], "trees": {}, "files": graph["files"], "tool": graph["tool"],
        "request": {"operation": "query", "expression": _bazel_query_expression({"attr": graph["attrs"]}), "selected": document, "flags": ["--output=streamed_jsonproto", "--incompatible_autoload_externally="] + _bazel_rc_flags(graph, "query"), "env": graph["attrs"].get("env", {})},
    })
    targets.extend(discovery["targets"])
    deferred.extend(discovery["deferred"])
    queries = [name]
    if graph["attrs"].get("test_query"):
        test_query = name + "_tests"
        test_discovery = _bazel_native_discovery({
            "prefix": test_query + "_", "result": test_query, "round": 0, "ready": [], "trees": {}, "files": graph["files"], "tool": graph["tool"],
            "request": {"operation": "query", "expression": graph["attrs"]["test_query"], "selected": document, "flags": ["--output=streamed_jsonproto", "--incompatible_autoload_externally="] + _bazel_rc_flags(graph, "query"), "env": graph["attrs"].get("env", {})},
        })
        targets.extend(test_discovery["targets"])
        deferred.extend(test_discovery["deferred"])
        queries.append(test_query)
    deferred.append(defer_graph(
        key = name + "_rules", after = ["./" + query for query in queries], implementation = "bazel_workspace_rules_ready",
        promises = {graph["name"] + "_ready": "bazel_resolved_graph"},
        selectors = {"bz_": "./" + graph["name"] + "_ready"},
        args = dict(graph, selected = document, query = name, inventory_repositories = inventory_repositories), read = {"./" + query: ["outcome.json", "stdout.txt"] for query in queries},
    ))
    return {"targets": targets, "deferred": deferred}

def bazel_workspace_extension_ready(ctx):
    state = ctx["args"]
    graph = state["graph"]
    record, outcome = _bazel_native_record(ctx, "./" + state["extension"] + "_evaluation")
    if outcome["exit_code"] != 0:
        fail("Bazel module extension did not complete")
    evaluated = json_decode(record["files"]["stdout.txt"])
    repositories = dict(state["repositories"])
    for canonical in evaluated["canonicalRepositories"]:
        repositories[canonical] = {"state": "pending", "producer": "./" + _bazel_graph_source_name(graph, canonical)}
    targets = [{"name": state["extension"], "kind": "bazel_module_metadata", "deps": ["./" + state["extension"] + "_evaluation"], "attrs": {
        "_phase": "native_result", "_native_result_path": record["output"], "_native_trees": {},
    }}]
    deferred = []
    for canonical in sorted(evaluated["canonicalRepositories"].keys()):
        invocation = _bazel_graph_native_context(graph, _bazel_selected_extension_repository(state["selected"], repositories, state["catalog"], evaluated, canonical), state["catalog"])
        name = _bazel_graph_source_name(graph, canonical)
        discovery = _bazel_native_discovery({
            "prefix": name + "_native_", "result": name, "round": 0, "ready": [], "trees": {}, "files": graph["files"], "tool": graph["tool"],
            "request": {"operation": "repository", "selected": invocation, "flags": ["--incompatible_autoload_externally="] + _bazel_rc_flags(graph, "repository"), "env": graph["attrs"].get("env", {})},
        })
        targets.extend(discovery["targets"])
        deferred.extend(discovery["deferred"])
    return {"targets": targets, "deferred": deferred}

def bazel_workspace_repository_requested(ctx):
    state = ctx["args"]
    graph = state["graph"]
    invocation = _bazel_graph_native_context(graph, _bazel_selected_repository_call(state["selected"], state["repositories"], state["catalog"], state["canonical"]), state["catalog"])
    evaluation = invocation["repository_evaluation"]
    spec = evaluation.pop("spec")
    evaluation["spec_json"] = "{\"repoRuleId\":" + _json_encode(spec["repoRuleId"]) + ",\"attributes\":" + state["attributes_json"] + "}"
    return _bazel_native_discovery({
        "prefix": state["name"] + "_native_", "result": state["name"], "round": 0, "ready": [], "trees": {}, "files": graph["files"], "tool": graph["tool"],
        "request": {"operation": "repository", "selected": invocation, "flags": ["--incompatible_autoload_externally="] + _bazel_rc_flags(graph, "repository"), "env": graph["attrs"].get("env", {})},
    })

def _bazel_graph_rules(text):
    rules = []
    for line in text.split("\n"):
        if not line.strip():
            continue
        record = json_decode(line)
        rule = record.get("rule")
        if rule == None or not rule["name"].startswith("//"):
            continue
        tags = [attribute.get("stringListValue", []) for attribute in rule.get("attribute", []) if attribute["name"] == "tags"]
        rules.append({"label": rule["name"], "kind": rule["ruleClass"], "manual": bool(tags and "manual" in tags[0])})
    return rules

def bazel_workspace_rules_ready(ctx):
    graph = ctx["args"]
    record, outcome = _bazel_native_record(ctx, "./" + graph["query"])
    if outcome["exit_code"] != 0:
        fail("Bazel workspace query did not complete")
    targets = []
    deferred = []
    builds = []
    tests = []
    test_labels = None
    if graph["attrs"].get("test_query"):
        test_record, test_outcome = _bazel_native_record(ctx, "./" + graph["query"] + "_tests")
        if test_outcome["exit_code"] != 0:
            fail("Bazel test query did not complete")
        test_labels = {rule["label"]: True for rule in _bazel_graph_rules(test_record["files"]["stdout.txt"])}
    names = {}
    for rule in _bazel_graph_rules(record["files"]["stdout.txt"]):
        name = _bazel_target_name(rule["label"])
        if name in names:
            fail("Bazel labels collide at graph target " + name)
        names[name] = True
        if not rule["manual"]:
            builds.append("./" + name)
        if _bazel_kind_for_rule(rule["kind"]) == "bazel_test" and ((test_labels != None and rule["label"] in test_labels) or (test_labels == None and not rule["manual"])):
            tests.append(name)
        analysis = name + "_analysis"
        state = {
            "prefix": analysis + "_", "result": analysis, "round": 0, "ready": [], "trees": {}, "files": graph["files"], "tool": graph["tool"],
            "request": {"operation": "aquery", "expression": "deps(" + rule["label"] + ")", "selected": graph["selected"], "flags": ["--output=jsonproto", "--include_file_write_contents", "--include_param_files", "--incompatible_autoload_externally="] + _bazel_rc_flags(graph, "aquery"), "env": graph["attrs"].get("env", {})},
        }
        lower = {"attrs": graph["attrs"], "rule": rule, "target": name, "analysis": analysis, "rc": graph.get("rc", {}), "inventory_repositories": graph.get("inventory_repositories", {})}
        if outcome.get("configured_outputs") and rule["kind"] != "test_suite":
            discovery = _bazel_native_discovery(dict(state, lower = lower))
        else:
            discovery = _bazel_native_discovery(state)
            discovery = _bazel_graph_prepare_lowering(dict(state, lower = lower), None, discovery)
        targets.extend(discovery["targets"])
        deferred.extend(discovery["deferred"])
    targets.append({"name": graph["name"] + "_ready", "kind": "bazel_resolved_graph", "deps": builds, "attrs": {"_default_test_roots": tests}})
    return {"targets": targets, "deferred": deferred}

def _bazel_graph_prepare_lowering(state, record, result):
    graph = state["lower"]
    label = graph["rule"]["label"]
    analysis = "./" + graph["analysis"]
    read = {analysis: ["outcome.json", "stdout.txt", "repositories.json", "configured-outputs.json"]}
    targets = result["targets"]
    deferred = result.get("deferred", [])
    outputs = None
    if record == None or json_decode(record["files"].get("configured-outputs.json", "{}")).get(label) == None:
        outputs = graph["analysis"] + "_outputs"
        discovery = _bazel_native_discovery({
            "prefix": outputs + "_", "result": outputs, "round": 0, "ready": state["ready"], "trees": state["trees"], "files": state["files"], "tool": state["tool"],
            "request": {"operation": "cquery", "expression": label, "selected": state["request"]["selected"], "flags": ["--output=starlark", "--starlark:expr='\\n'.join([f.path for f in target.files.to_list()] + [f.path for f in getattr(providers(target).get('OutputGroupInfo'), '_hidden_top_level_INTERNAL_', depset()).to_list()] + [f.path for f in getattr(providers(target).get('OutputGroupInfo'), '_validation', depset()).to_list()])", "--incompatible_autoload_externally="] + _bazel_rc_flags(graph, "cquery"), "env": graph["attrs"].get("env", {})},
        })
        targets.extend(discovery["targets"])
        deferred.extend(discovery["deferred"])
        read["./" + outputs] = ["outcome.json", "stdout.txt"]
    deferred.append(defer_graph(
        key = graph["analysis"] + "_lower", after = list(read.keys()), implementation = "bazel_workspace_actions_ready",
        promises = _bazel_native_promises(state), args = dict(graph, outputs = outputs), read = read,
    ))
    return {"targets": targets, "deferred": deferred}

def bazel_workspace_actions_ready(ctx):
    graph = ctx["args"]
    record, outcome = _bazel_native_record(ctx, "./" + graph["analysis"])
    if outcome["exit_code"] != 0:
        fail("Bazel action analysis did not complete")
    label = graph["rule"]["label"]
    extra = []
    if graph.get("outputs"):
        extra = ["./" + graph["outputs"]]
        output_record, _ = _bazel_native_record(ctx, extra[0])
        outputs = [line for line in output_record["files"]["stdout.txt"].split("\n") if line]
    else:
        outputs = json_decode(record["files"]["configured-outputs.json"])[label]
    actions = _bazel_required_actions(_bazel_parse_aquery(record["files"]["stdout.txt"]), outputs, selected_outputs_only = True)
    sources = sorted({path: True for action in actions for path in action["inputs"] if not path.startswith("external/") and not path.startswith("bazel-out/")}.keys())
    attrs = {key: value for key, value in graph["attrs"].items() if key in ["env", "toolchain_inputs", "test_env", "coverage_per_test", "coverage_sources"]}
    attrs.update({"bazel_label": graph["rule"]["label"], "bazel_rule_kind": graph["rule"]["kind"], "_bazel_resolved": True, "_graph_actions": record["files"]["stdout.txt"], "_graph_outputs": outputs, "_graph_repositories": json_decode(_bazel_graph_file(ctx, "./" + graph["analysis"], "repositories.json"))})
    attrs["_graph_analysis_paths"] = outcome.get("analysis_paths", {})
    attrs["_dependency_inventories"] = _bazel_dependency_inventories(ctx, actions, graph.get("inventory_repositories", {}), outputs = outputs)
    return {"targets": [{"name": graph["target"], "kind": _bazel_kind_for_rule(graph["rule"]["kind"]), "deps": ["./" + graph["analysis"]] + extra, "srcs": sources, "attrs": attrs}]}

def _bazel_graph_local_source(ctx):
    attrs = ctx["attr"]
    staging = ctx["scratch_dir"] + "/repository-result"
    prepare_path(staging, kind = "remove")
    source = attrs["_native_source"]
    if attrs["_native_source_host"]:
        materialize_host_tree(source, staging + "/repository")
    else:
        copy_path(source, staging + "/repository", kind = "tree")
    write_path(staging + "/outcome.json", _json_encode({"format": 1, "status": "complete", "exit_code": 0, "repository": attrs["_native_repository"]}))
    out = declare_output("result")
    copy_path(staging, out, kind = "tree")
    return {"label_id": ctx["label"]["id"], "artifact_root": out}

def _bazel_resolved_graph_impl(ctx):
    return {"bazel_workspace": True, "bazel_target": True, "label_id": ctx["label"]["id"], "targets": ctx["deps"]}

def _bazel_graph_runfiles_entries(content, paths, inputs):
    if not all([paths.get(key) for key in ["execution_root", "output_base", "workspace"]]):
        fail("Bazel analysis did not publish the paths needed to normalize its runfiles manifest")
    allowed = {path: True for path in inputs}
    entries = _bazel_manifest_entries(content, paths, paths["workspace"])
    destinations = {"manifest": True}
    spellings = {}
    for name, source in entries:
        key = _bazel_native_relative(name).lower()
        if any([character != "\n" and (character < " " or character > "~") for character in name.elems()]):
            fail("Bazel runfiles destination is not portable ASCII: " + name)
        if key in destinations:
            fail("Duplicate or reserved Bazel runfiles destination: " + name)
        destinations[key] = True
        if source and _bazel_native_relative(source) not in allowed:
            fail("Bazel runfiles source is not a declared input: " + source)
    for name, _ in entries:
        parts = name.split("/")
        for index in range(1, len(parts)):
            prefix = "/".join(parts[:index])
            key = prefix.lower()
            if key in destinations or spellings.get(key, prefix) != prefix:
                fail("Bazel runfiles contains overlapping destinations: " + name)
            spellings[key] = prefix
    return entries

def _bazel_graph_runfiles(actions, paths):
    producers = {output: action for action in actions for output in action["outputs"]}
    trees = {}
    for action in actions:
        if action["mnemonic"] != "RunfilesTree":
            continue
        tree = _bazel_native_relative(action["outputs"][0])
        manifest = tree + "_manifest"
        source = producers.get(manifest)
        links = producers.get(tree + "/MANIFEST")
        if (not tree.endswith(".runfiles") or source == None or source["mnemonic"] != "SourceSymlinkManifest" or source["file_contents"] == None or
            links == None or links["mnemonic"] != "SymlinkTree" or links["inputs"] != [manifest] or tree + "/MANIFEST" not in action["inputs"]):
            fail("Unsupported Bazel runfiles action layout: " + tree)
        trees[tree] = _bazel_graph_runfiles_entries(source["file_contents"], paths, action["inputs"])
    return trees

def _bazel_graph_actions_impl(ctx, providers):
    actions = _bazel_required_actions(_bazel_parse_aquery(ctx["attr"]["_graph_actions"]), ctx["attr"]["_graph_outputs"], selected_outputs_only = True)
    if ctx["capability"] not in ["build", "metadata"]:
        _diagnostic_fail("bazel_graph_capability_pending", None, "Graph-owned Bazel test and run lowering is not implemented", "Build the target without invoking native dependency selection")
    if ctx["capability"] == "metadata":
        return {"label_id": ctx["label"]["id"], providers[0]: True}
    classes = [_bazel_classify_action(action) for action in actions]
    repositories = ctx["attr"]["_graph_repositories"]
    paths = dict(ctx["attr"].get("_graph_analysis_paths", {}), staged_repositories = repositories)
    trees = _bazel_graph_runfiles(actions, paths)
    tree_manifests = {tree + "_manifest": entries for tree, entries in trees.items()}
    tree_links = {tree + "/MANIFEST": True for tree in trees}
    tree_inputs = {tree: [tree + "_manifest"] + [source for _, source in entries if source] for tree, entries in trees.items()}
    for index in range(len(actions)):
        cls = classes[index]
        action = actions[index]
        if cls == "spawn" and any([path in tree_links for path in action["inputs"]]):
            _diagnostic_fail("bazel_graph_action_pending", None, "A Bazel spawn declares a runfiles MANIFEST without its tree as the producer", "Direct runfiles MANIFEST edges are not supported by graph-owned lowering")
        if cls not in ["spawn", "write", "empty_write", "symlink"] and not (
            cls == "symlink_tree" and (action["outputs"][0] in trees or action["outputs"][0] in tree_links)
        ):
            _diagnostic_fail("bazel_graph_action_pending", None, "Unsupported graph-owned Bazel action contract: " + cls, "Native build delegation is unavailable for a graph-resolved workspace")
    shadow = declare_output("execroot")
    producers = {path: True for action in actions for path in action["outputs"]}
    sources = sorted({path: True for action in actions for path in action["inputs"] if _bazel_input_producer(path, producers) == None}.keys())
    for path in sources:
        if path.startswith("external/"):
            repository, _, relative = path[len("external/"):].partition("/")
            root = repositories.get(repository)
            if not root:
                fail("Bazel action input has no resolved repository producer: " + repository)
            copy_path(root + "/" + relative, shadow + "/" + path)
        elif path.startswith("bazel-out/"):
            fail("Bazel generated input has no declared producer: " + path)
        else:
            copy_path(_package_relative(ctx, path), shadow + "/" + path)
    identity = _bazel_toolchain_identity(ctx)
    for index in _bazel_topological_sort(actions):
        action = actions[index]
        cls = classes[index]
        if cls == "spawn":
            inputs = list(action["inputs"])
            for path in action["inputs"]:
                inputs.extend(_bazel_input_producer(path, tree_inputs) or [])
            _bazel_emit_spawn_action(ctx, dict(action, inputs = _unique(inputs)), index, shadow, identity)
        elif cls == "symlink":
            _bazel_emit_symlink_action(ctx, action, index, shadow)
        elif cls == "write":
            output = action["outputs"][0]
            if output in tree_manifests:
                write_path(shadow + "/" + output, _bazel_manifest_content(tree_manifests[output], workspace_root() + "/" + shadow))
            else:
                _bazel_emit_write_action(ctx, action, index, shadow)
        elif cls == "symlink_tree":
            tree = action["outputs"][0]
            if tree in trees:
                destination = shadow + "/" + tree
                prepare_path(destination, kind = "remove")
                for name, source in trees[tree]:
                    if source:
                        link_path(shadow + "/" + source, destination + "/" + name)
                    else:
                        write_path(destination + "/" + name, "")
                link_path(destination + "_manifest", destination + "/MANIFEST")
        else:
            _bazel_emit_empty_write_action(ctx, action, index, shadow)
    return {"label_id": ctx["label"]["id"], "execution_mode": "own", "action_count": len(actions), providers[0]: True}

def _bazel_workspace_example(entrypoint = None):
    return example(
        "bazel-workspace-native-project",
        name = "Bazel native integration seed",
        use_when = "Load and execute a Bazel workspace natively without invoking the bazel binary.",
        entrypoint = entrypoint,
    )

_BAZEL_GENERATED_EXAMPLES = [_bazel_workspace_example("bazel_workspace")]

bazel_resolved_graph = target_kind(
    docs = "Graph-resolved Bazel workspace build roots. Native tools do not select its module versions.",
    attrs = [attr("_default_test_roots", "list<string>", default = "[]", docs = "Resolver-owned test roots.", configurable = False)],
    deps = [dep("deps", ["bazel_target"])], providers = ["bazel_workspace", "bazel_target"],
    capabilities = [capability("build", [])], impl = _bazel_resolved_graph_impl,
    examples = _BAZEL_GENERATED_EXAMPLES,
)
