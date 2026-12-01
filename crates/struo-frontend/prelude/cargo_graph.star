def _cargo_graph_name(ctx, value):
    return ctx["label"]["name"] + "_resolve_" + content_sha256(_json_encode(value))[:24]

def _cargo_graph_input(ctx, name):
    for producer, outputs in ctx["inputs"].items():
        if producer.split("/")[-1] == name:
            if len(outputs) != 1:
                fail("Cargo source producer must declare exactly one output")
            return outputs[0]
    fail("missing declared Cargo producer `" + name + "`")

def _cargo_registry_metadata_impl(ctx):
    options = {"git_revision": ctx["attr"]["git_revision"]} if ctx["attr"].get("git_revision") != None else {}
    if ctx["attr"].get("git_object_prefix", False):
        options["git_object_prefix"] = True
    fetch_response(url = ctx["attr"]["url"], destination = declare_output("response"), trust_identity = "cargo-registry-v1", refresh_identity = ctx["attr"].get("refresh") or "retained-v1", max_bytes = 8 * 1024 * 1024, allow_not_found = not ctx["attr"]["url"].startswith("git+"), **options)
    return {}

def _cargo_source_impl(ctx):
    output = declare_output("source")
    if ctx["attr"].get("revision"):
        git_acquire(url = ctx["attr"]["url"], revision = ctx["attr"]["revision"], destination = output, submodules = "recursive")
    else:
        download(urls = [ctx["attr"]["url"]], destination = output, integrity = {"sha256": ctx["attr"]["checksum"]}, extract = "tar.gz", strip_components = 1)
    return {"source_root": output}

cargo_registry_metadata = target_kind(
    docs = "Bounded registry metadata observation used by Cargo graph resolution.",
    attrs = [attr("url", "string", required = True, configurable = False), attr("refresh", "string", default = "retained-v1", configurable = False), attr("git_revision", "string", docs = "Cargo-admissible historical Git expression, resolved to an exact commit before source acquisition.", configurable = False), attr("git_object_prefix", "bool", default = "false", docs = "Resolve a hexadecimal revision base as a unique object prefix without reference-name fallback.", configurable = False)],
    providers = ["cargo_registry_metadata"],
    capabilities = [capability("build", [])],
    examples = [example("cargo-registry-package", name = "Cargo registry package graph", use_when = "Observe registry metadata and acquire a checksum-pinned crate before compiling its consumer.")],
    impl = _cargo_registry_metadata_impl,
)

cargo_source = target_kind(
    docs = "One Cargo source acquired by its native archive checksum or exact Git commit.",
    attrs = [attr("url", "string", required = True, configurable = False), attr("checksum", "string", required = True, configurable = False), attr("revision", "string", docs = "Exact Git commit instead of an archive checksum, including recursively pinned Git submodules.", configurable = False)],
    providers = ["cargo_source"],
    capabilities = [capability("build", [])],
    examples = [example("cargo-registry-package", name = "Cargo registry package graph", use_when = "Acquire a checksum-pinned crate as an explicit compiler input.")],
    impl = _cargo_source_impl,
)

def _cargo_graph_definitions_impl(ctx):
    return {}

cargo_graph_definitions = target_kind(
    docs = "Cargo graph definition completion, without compiling declared packages.",
    providers = ["cargo_graph_definitions"],
    capabilities = [capability("build", [])],
    examples = [example("cargo-registry-package", name = "Cargo registry package graph", use_when = "Retain definition completion separately from crate compilation.")],
    impl = _cargo_graph_definitions_impl,
)

cargo_compile_unit = target_kind(
    docs = "Manifest-ready selected Cargo compile unit, demanded independently of its consumer definition.",
    deps = [dep("deps", ["rust_crate", "rust_proc_macro"], "The exact selected compile unit.")],
    providers = ["cargo_compile_unit"],
    capabilities = [capability("build", [])],
    examples = [example("cargo-registry-package", name = "Cargo registry package graph", use_when = "Make a selected crate build-reachable before its consumer is ready.")],
    impl = _cargo_graph_definitions_impl,
)

def cargo_graph_definitions_complete(ctx):
    return {"targets": [{"name": ctx["args"]["definitions"], "kind": "cargo_graph_definitions"}]}

def _cargo_graph_registry(ctx, source):
    configuration = _cargo_config_document(ctx)
    sources = configuration.get("source") or {}
    name = "crates-io" if source in _CARGO_CRATES_IO_SOURCES else ""
    if not name:
        matches = [name for name, entry in sources.items() if entry.get("registry") and _cargo_registry_source(entry["registry"]) == source]
        if len(matches) > 1:
            fail("Cargo registry identity has multiple configured source entries")
        name = matches[0] if matches else ""
    seen = {}
    for _ in range(len(sources) + 1):
        entry = sources.get(name) or {}
        replacement = entry.get("replace-with")
        if not replacement:
            unsupported = [selector for selector in ["directory", "local-registry", "git"] if selector in entry]
            if unsupported:
                fail("unsupported Cargo source replacement `" + name + "`: " + ", ".join(unsupported) + "; Cargo graph acquisition currently requires a sparse registry")
            location = entry.get("registry") or ("sparse+https://index.crates.io/" if source in _CARGO_CRATES_IO_SOURCES else source)
            if not location.startswith("sparse+"):
                return "git+" + location.removeprefix("registry+")
            return location.removeprefix("sparse+").rstrip("/") + "/"
        if replacement in seen or replacement not in sources:
            fail("Cargo source replacement is missing or cyclic: `" + replacement + "`")
        seen[replacement] = True
        name = replacement
    fail("Cargo source replacement did not converge")

def _cargo_graph_index_path(name):
    name = name.lower()
    if not name or any([character not in "abcdefghijklmnopqrstuvwxyz0123456789_-" for character in name.elems()]):
        fail("invalid Cargo registry package name `" + name + "`")
    if len(name) <= 2:
        return str(len(name)) + "/" + name
    if len(name) == 3:
        return "3/" + name[0] + "/" + name
    return name[:2] + "/" + name[2:4] + "/" + name

def _cargo_graph_round(args):
    original = args["ctx"]
    seen = args["seen"]
    packages = args["packages"] + _cargo_registry_candidates(args.get("registry_packages", []))
    available = {}
    for key in seen:
        source, name = json_decode(key)
        available[(None if source.startswith("git+") else name, source)] = True
    answer = _cargo_graph_solve(args, packages, metadata_available = available)
    if answer["status"] == "resolved":
        return _cargo_graph_acquire(dict(args, packages = packages, registry_packages = []), answer)
    request = answer["request"]
    source = request["source"]
    if source.startswith("git+"):
        key = _json_encode([source, "git"])
        requests = {key: dict(request, git = True, key = key)}
    else:
        requests = {}
        for name in ["", request["name"]]:
            key = _json_encode([source, name])
            if key not in seen:
                requests[key] = {"source": source, "name": name}
    if len(seen) + len(requests) > 512:
        fail("Cargo registry discovery exceeds 512 metadata observations")
    for key in sorted(requests):
        request = requests[key]
        repository = request["source"] if request.get("git", False) else _cargo_graph_registry(original, request["source"])
        if repository.startswith("git+"):
            return _cargo_git_round(args, dict(request, key = key), repository)
    targets = []
    read = {}
    pending = []
    for key in sorted(requests):
        request = requests[key]
        name = _cargo_graph_name(original, ["index", request["source"], request["name"]])
        base = _cargo_graph_registry(original, request["source"])
        path = _cargo_graph_index_path(request["name"]) if request["name"] else "config.json"
        targets.append({"name": name, "kind": "cargo_registry_metadata", "attrs": {"url": base + path, "refresh": _rust_attr(original, "metadata_refresh", "retained-v1")}})
        read["./" + name] = ["body", "response.json"]
        pending.append(dict(request, producer = name))
        seen[key] = True
    next_args = dict(args, pending = pending, round = args["round"] + 1)
    return {"targets": targets, "deferred": [defer_graph(key = _cargo_graph_name(original, ["metadata", args["round"]]), after = sorted(read), read = read, implementation = "cargo_graph_metadata", promises = args["promises"], args = next_args)]}

def cargo_graph_metadata(ctx):
    args = ctx["args"]
    for request in args["pending"]:
        output = _cargo_graph_input(ctx, request["producer"])
        if json_decode(output["files"]["response.json"])["status"] != "found":
            if not request["name"]:
                fail("Cargo registry configuration was not found")
            continue
        text = output["files"]["body"]
        if request["name"]:
            args["registry_packages"].extend(_cargo_registry_packages(text, request["source"], request["name"], max_work = 2000000, compact = True))
        else:
            args["registries"][request["source"]] = json_decode(text)
    return _cargo_graph_round(args)

def _cargo_graph_solve(args, packages, metadata_available = None):
    # Registry observation already validates requirements, even for versions never tried by the solver.
    answer = _cargo_resolve_manifest_graph(packages, args["roots"], locked = args["locked"], resolver = args["resolver"], host = args["host"], target = args["target"], dev_units = True, incompatible_rust_versions = args["rust_policy"], rustc_version = args["rustc_version"], max_work = 4000000, metadata_available = metadata_available, validated_registry = True)
    if answer["status"] not in ["resolved", "needs_metadata"]:
        fail(answer["diagnostic"]["message"])
    return answer

def _cargo_graph_closure(seeds, edges, budget):
    result = {}
    pending = list(seeds)
    for _ in range(max(0, budget[0]) + 1):
        if not pending:
            return result
        identity = pending.pop()
        if not _cargo_solver_spend(budget, 1):
            break
        if identity not in result:
            result[identity] = True
            pending.extend(edges.get(identity) or [])
    fail("Cargo per-consumer lowering exhausted its work budget")

def _cargo_graph_consumer_lowering(args, answer):
    selection = answer["selection"]["packages"]
    edges = {_cargo_solver_identity(package): [tuple(edge["package"]) for edge in package["dependency_edges"]] for package in selection}
    parents = {}
    for parent, children in edges.items():
        for child in children:
            parents.setdefault(child, []).append(parent)
    budget = [4000000]
    deferred = []
    completed = []
    boundaries = {}
    consumers = []
    selected_units = {(tuple(unit["package"]), unit["context"]): unit for unit in answer["units"]}
    variants = _cargo_host_variants(selected_units, budget)
    for consumer in args["consumers"]:
        identity = tuple(consumer["identity"])
        host = selected_units.get((identity, "host"))
        target = selected_units.get((identity, "target"))
        promises = dict(consumer["promises"])
        package = [package for package in args["packages"] if _cargo_solver_identity(package) == identity][0]
        if host != None and (args["split_host"] or identity in variants) and not package.get("proc_macro", False):
            library = _cargo_workspace_name(package["name"])
            for name, kind in consumer["promises"].items():
                if kind == "rust_library":
                    promises[library + "-host" + name.removeprefix(library)] = "rust_library"
        consumers.append(dict(consumer, promises = promises))
    if not any([unit["context"] == "host" for unit in answer["units"]]):
        for unit in answer["units"]:
            identity = tuple(unit["package"])
            if identity[2].startswith("path+"):
                continue
            ready = _cargo_graph_name(args["ctx"], ["compile", list(identity)])
            boundaries[identity] = "./" + ready
            consumers.append({"identity": list(identity), "name": "", "promises": {ready: "cargo_compile_unit"}, "ready": ready})
    prepared = {_cargo_solver_identity(package): package for package in answer["packages"]}
    units = {tuple(unit["package"]): unit for unit in answer["units"] if unit["context"] == "target"}
    for consumer in consumers:
        descendants = _cargo_graph_closure([tuple(consumer["identity"])], edges, budget)
        # Incoming contexts and shared features depend on every ancestor of the emitted closure.
        required = _cargo_graph_closure(descendants, parents, budget)
        acquisitions = [item for item in args["acquisitions"] if tuple(item["identity"]) in required or _rust_attr(args["ctx"], "build_script_sources", {})]
        read = {"./" + item["producer"]: ["Cargo.toml"] for item in acquisitions}
        gate = _cargo_graph_name(args["ctx"], ["lower", consumer["identity"]])
        completed.append("./" + gate)
        promises = dict(consumer["promises"])
        promises[gate] = "cargo_graph_definitions"
        identity = tuple(consumer["identity"])
        demands = []
        if "ready" not in consumer:
            for edge in (units.get(identity) or {}).get("dependencies", []):
                dependency = prepared[identity]["dependencies"][edge["slot"]]
                boundary = boundaries.get(tuple(edge["package"]))
                if boundary != None and dependency.get("cargo_kind") in [None, "normal"]:
                    demands.append(boundary)
        build_deps = {name: sorted(_unique(demands)) for name in consumer["promises"]} if demands else {}
        deferred.append(defer_graph(key = gate, after = sorted(read), read = read, implementation = "cargo_graph_lower", promises = promises, build_deps = build_deps, args = dict(args, acquisitions = acquisitions, emit = [list(identity) for identity in sorted(descendants)], consumer = consumer["name"], gate = gate, ready = consumer.get("ready"), unit_identity = consumer["identity"], demands = build_deps)))
    deferred.append(defer_graph(key = args["definitions"], after = completed, implementation = "cargo_graph_definitions_complete", promises = {args["definitions"]: "cargo_graph_definitions"}, args = {"definitions": args["definitions"]}))
    return deferred

def _cargo_graph_acquire(args, answer):
    if args.get("publication") != None:
        return _cargo_graph_lock_output(args, answer)
    selected = {_cargo_solver_identity(package): True for package in answer["selection"]["packages"]}
    packages = [_cargo_registry_unpack(package) for package in args["packages"] if _cargo_solver_identity(package) in selected]
    targets = []
    acquisitions = []
    locked = {_cargo_solver_identity(package): package for package in args["locked"]}
    for package in packages:
        if package.get("workspace_member", False) or package["source"].startswith("path+"):
            continue
        if package["source"].startswith("git+"):
            continue
        pin = locked.get(_cargo_solver_identity(package))
        if pin != None and pin.get("checksum") != None and pin["checksum"] != package["checksum"]:
            fail("Cargo registry checksum disagrees with Cargo.lock for `" + package["name"] + "@" + package["version"] + "`")
        name = _cargo_graph_name(args["ctx"], ["source", list(_cargo_solver_identity(package)), package["checksum"]])
        registry = args["registries"][package["source"]]
        url = registry["dl"]
        if "{" not in url:
            url = url.rstrip("/") + "/{crate}/{version}/download"
        prefix = _cargo_graph_index_path(package["name"]).rsplit("/", 1)[0]
        for field, value in [("crate", package["name"]), ("version", package["version"]), ("sha256-checksum", package["checksum"]), ("prefix", prefix), ("lowerprefix", prefix.lower())]:
            url = url.replace("{" + field + "}", value)
        if "{" in url or "}" in url:
            fail("unsupported Cargo registry download placeholder")
        targets.append({"name": name, "kind": "cargo_source", "attrs": {"url": url, "checksum": package["checksum"]}})
        acquisitions.append({"producer": name, "identity": list(_cargo_solver_identity(package))})
    args = dict(args, packages = packages, acquisitions = acquisitions)
    return {"targets": targets, "deferred": _cargo_graph_consumer_lowering(args, answer)}

def cargo_graph_lower(ctx):
    args = ctx["args"]
    acquired = {}
    for acquisition in args["acquisitions"]:
        acquired[tuple(acquisition["identity"])] = (_cargo_graph_input(ctx, acquisition["producer"]), acquisition["producer"])
    packages = []
    producers = {_cargo_solver_identity(package): package["_graph_producer"] for package in args["packages"] if package.get("_graph_producer")}
    for package in args["packages"]:
        source = acquired.get(_cargo_solver_identity(package))
        if source != None:
            output, producer = source
            document = toml_decode(output["files"]["Cargo.toml"])
            root = _workspace_absolute(output["output"])
            registries = {name: value["index"] for name, value in (_cargo_config_document(args["ctx"]).get("registries") or {}).items() if value.get("index")}
            readmes = [name for name in _CARGO_DEFAULT_READMES if name in output["entries"] and host_file_exists(root + "/" + name)]
            manifest = _cargo_manifest_package(document, root, registries = registries, files = readmes)
            if manifest["name"] != package["name"] or manifest["version"] != package["version"]:
                fail("Cargo archive manifest disagrees with its selected registry identity")
            targets = _cargo_manifest_targets(manifest, document, output["entries"])
            package = dict(manifest, source = package["source"], dependencies = package["dependencies"], features = package["features"], checksum = package["checksum"], targets = targets, proc_macro = any(["proc-macro" in target["kind"] for target in targets]), _graph_source_root = output["output"])
            producers[_cargo_solver_identity(package)] = producer
        packages.append(package)
    answer = _cargo_graph_solve(args, packages)
    ids = {_cargo_solver_identity(package): _json_encode(list(_cargo_solver_identity(package))) for package in packages}
    units = {(tuple(unit["package"]), unit["context"]): unit for unit in answer["units"]}
    variants = _cargo_host_variants(units, [4000000])
    split_host = args["split_host"] or bool(variants)
    members = [ids[_cargo_solver_identity(package)] for package in packages if package.get("workspace_member", False)]
    metadata = {"packages": [dict(package, id = ids[_cargo_solver_identity(package)], source = None if package["source"].startswith("path+") else package["source"], _graph_host_source_root = _cargo_package_root(package) if package["source"].startswith("path+") else "", _graph_share_host = not args["split_host"] and _cargo_solver_identity(package) not in variants, _graph_member_host = (args["split_host"] or _cargo_solver_identity(package) in variants) and (_cargo_solver_identity(package), "host") in units and not package.get("proc_macro", False)) for package in packages], "workspace_root": args["local"]["root"], "workspace_members": members, "workspace_default_members": [ids[_cargo_solver_identity(package)] for package in packages if package.get("workspace_member", False) and _parent_dir(package["manifest_path"]) in args["local"]["default_members"]], "resolve": {"nodes": _cargo_local_nodes(answer["packages"], units, ids, "target")}}
    host_metadata = dict(metadata, resolve = {"nodes": _cargo_local_nodes(answer["packages"], units, ids, "host")})
    original = args["ctx"]
    resolution = _cargo_metadata_resolution(dict(original, attrs = dict(original["attrs"], split_host_variants = split_host)), metadata, host_metadata)
    resolved = dict(resolution, metadata = metadata, host_metadata = host_metadata, split_host = split_host)
    emitted = _cargo_workspace_emit(original, resolved)
    duplicate_counts = _cargo_duplicate_counts(metadata["packages"], {member: True for member in members})
    by_name = {_cargo_target_name(package, duplicate_counts, _rust_target(original)): producers.get(_cargo_solver_identity(package)) for package in metadata["packages"] if package.get("source") != None}
    for target in emitted["targets"]:
        producer = by_name.get(target["name"].removesuffix("-host"))
        if producer:
            target.setdefault("dependencies", {})["source_deps"] = ["./" + producer]
    if args.get("emit") != None:
        emitted_ids = {ids[tuple(identity)]: True for identity in args["emit"]}
        names = {_cargo_target_name(package, duplicate_counts, _rust_target(original)): True for package in metadata["packages"] if package["id"] in emitted_ids and package["id"] not in members}
        targets = [target for target in emitted["targets"] if target["attrs"].get("cargo_package") == args["consumer"] or target["name"].removesuffix("-host") in names]
        for target in targets:
            if target["attrs"].get("cargo_package") == args["consumer"]:
                target.setdefault("dependencies", {})["resolution_deps"] = ["./" + args["definitions"]]
                if target["name"] in args["demands"]:
                    target["dependencies"]["readiness_deps"] = args["demands"][target["name"]]
        targets.append({"name": args["gate"], "kind": "cargo_graph_definitions"})
        if args.get("ready") != None:
            package = [package for package in metadata["packages"] if package["id"] == ids[tuple(args["unit_identity"])]][0]
            name = _cargo_target_name(package, duplicate_counts, _rust_target(original))
            if name not in [target["name"] for target in targets]:
                fail("Cargo manifest-ready boundary has no selected compile unit")
            targets.append({"name": args["ready"], "kind": "cargo_compile_unit", "deps": ["./" + name]})
        return {"targets": targets}
    return {"targets": emitted["targets"]}

def _cargo_graph_resolver(ctx, publish = False):
    if not _rust_attr(ctx, "metadata_refresh", "retained-v1").strip():
        _diagnostic_fail("cargo.metadata_refresh", "metadata_refresh", "Cargo metadata_refresh must not be blank", "Set a nonblank observation identity, such as retained-v1 or refresh-v2.")
    if _rust_attr(ctx, "metadata_file", "") or _rust_attr(ctx, "vendor_dir", ""):
        return None
    local = _cargo_local_packages(ctx, _package_relative(ctx, _rust_attr(ctx, "manifest", "Cargo.toml")), external = True)
    if local == None:
        fail("Cargo graph patch/replace resolution is not implemented; native resolution will not be invoked")
    packages = local["packages"]
    if not publish and not any([dependency.get("source") and not dependency["source"].startswith("path+") for package in packages for dependency in package["dependencies"] if dependency.get("kind") != "dev" or package["workspace_member"]]):
        return None
    roots = _cargo_local_roots(ctx, local)
    ids = {_cargo_solver_identity(package): _json_encode(list(_cargo_solver_identity(package))) for package in packages}
    prepared = _cargo_selection_packages(packages, [1000000])
    nodes = [{"id": ids[_cargo_solver_identity(package)], "deps": [], "features": _cargo_feature_closure(package, roots[index]["features"], default_features = roots[index]["default_features"])["features"]} for index, package in enumerate([package for package in prepared if package.get("workspace_member", False)])]
    metadata = {"packages": [dict(package, id = ids[_cargo_solver_identity(package)], source = None) for package in packages], "_struo_workspace_inputs": local["manifest_inputs"], "workspace_members": [ids[_cargo_solver_identity(package)] for package in packages if package["workspace_member"]], "resolve": {"nodes": nodes}}
    probe = host_which("rustc")
    sysroot = host_cached_command([probe, "--print", "sysroot"], inputs = []).strip()
    rustc = sysroot + "/bin/" + _host_exe("rustc")
    version = host_cached_command([rustc, "--version", "--verbose"], inputs = [])
    host_triple = _rust_host_triple_from_version(version)
    if not publish:
        ctx = dict(ctx, _cargo_rustc = [rustc, host_triple])
        ctx = dict(ctx, _cargo_shared_attrs = _cargo_shared_attrs(ctx))
    seed = {"targets": [{"name": ctx["label"]["name"] + "_proposal", "kind": "cargo_lock_output", "attrs": {}}], "roots": ["./" + ctx["label"]["name"] + "_proposal"], "attrs": {}} if publish else _cargo_workspace_emit(ctx, {"metadata": metadata, "specs": [], "split_host": False})
    host = _cargo_local_platform(rustc, host_triple)
    document = local["document"]
    resolver = (document.get("workspace") or {}).get("resolver", document.get("package", {}).get("resolver"))
    if resolver == None:
        root_package = [package for package in packages if _parent_dir(package["manifest_path"]) == local["root"]]
        edition = root_package[0]["edition"] if root_package else "2015"
        resolver = "3" if edition == "2024" else ("2" if edition == "2021" else "1")
    lock = (ctx.get("files") or {}).get(_rust_attr(ctx, "lockfile", "Cargo.lock"))
    args = {"ctx": ctx, "local": local, "packages": packages, "roots": roots, "resolver": resolver, "host": host, "target": host if not _rust_target(ctx) or _rust_target(ctx) == host_triple else _cargo_local_platform(rustc, _rust_target(ctx)), "split_host": _cargo_requires_host_variants(ctx, _rust_target(ctx), host_triple), "rustc_version": version.split(" ")[1], "rust_policy": (_cargo_config_document(ctx).get("resolver") or {}).get("incompatible-rust-versions"), "locked": _cargo_lock_packages(toml_decode(lock), retain_replacements = True) if lock != None else [], "seen": {}, "registries": {}, "round": 0, "promises": {target["name"]: target["kind"] for target in seed["targets"]}}
    args["registry_packages"] = []
    args["consumers"] = [{"identity": list(_cargo_solver_identity(package)), "name": package["name"], "promises": {target["name"]: target["kind"] for target in seed["targets"] if target["attrs"].get("cargo_package") == package["name"]}} for package in packages if package["workspace_member"]]
    args["definitions"] = _cargo_graph_name(ctx, ["definitions"])
    if publish:
        policy = _rust_attr(ctx, "update", "retained")
        if policy not in ["retained", "all"]:
            fail("Cargo lock update must be `retained` or `all`")
        args["publication"] = _cargo_lock_snapshot(ctx, local, lock)
        args["publication_locked"] = args["locked"]
        if policy == "all":
            args["locked"] = []
    result = _cargo_graph_round(args)
    result["roots"] = seed["roots"]
    result["attrs"] = seed["attrs"]
    return result
