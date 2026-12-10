# Sources a lockfile already pins, acquired while selection is being solved.
#
# A lockfile names the version every dependency edge selects, so the settled
# version graph can be read from it instead of being solved. Activating
# features and platforms over that graph gives the compile units selection
# will reach, and their sources can start downloading at once. Selection still
# decides what is built: it requests each source by the same name, and a
# lockfile it cannot follow only means that some sources are requested later.

def _cargo_locked_selection(prepared, locked, budget):
    entries = {package["id"]: package for package in locked}
    pins = {}
    for package in locked:
        source = package["source"]
        if source.startswith(("registry+", "sparse+")):
            source = _cargo_registry_source(source, allow_invalid = True)
        pins[(package["name"], package["version"], source)] = package
    known = {}
    for package in prepared:
        known.setdefault((package["name"], package["source"]), []).append(package["version"])
    selection = []
    for package in prepared:
        dependencies = package["dependencies"]
        if not _cargo_solver_spend(budget, 1 + len(dependencies)):
            return None
        local = package["source"].startswith("path+")
        pin = pins.get((package["name"], package["version"], "" if local else package["source"]))
        pinned = {}
        for id in pin["dependencies"] if pin != None else []:
            dependency = entries[id]
            pinned.setdefault(dependency["name"], {})[dependency["version"]] = True
        edges = []
        for slot, request in enumerate(dependencies):
            versions = known.get((request["name"], request["source"]), [])
            if not request["source"].startswith("path+"):
                versions = [version for version in versions if version in pinned.get(request["name"], {})]
            if versions:
                comparators = _cargo_version_requirement(request["req"], allow_invalid = True)
                if comparators == None or not _cargo_solver_spend(budget, len(versions) * (1 + len(comparators))):
                    return None
                versions = [version for version in versions if _cargo_version_matches(comparators, _cargo_version_parse(version))]
            if len(versions) == 1:
                edges.append({"slot": slot, "package": [request["name"], versions[0], request["source"]]})
        selection.append({"name": package["name"], "version": package["version"], "source": package["source"], "dependency_edges": edges})
    return {"packages": selection}

# The compile units of a workspace whose lockfile is followed exactly, or None
# when they cannot be told from the lockfile alone.
def _cargo_locked_units(packages, locked, roots, resolver, host, target, max_work = 4000000):
    budget = [max_work]
    prepared = _cargo_selection_packages(packages, budget)
    if prepared == None:
        return None
    selection = _cargo_locked_selection(prepared, locked, budget)
    if selection == None:
        return None
    return _cargo_compile_contexts(prepared, selection, roots, resolver, host, target, True, budget, partial = True)

# For each workspace package, the registry packages its compile units reach.
def _cargo_locked_reach(units, consumers, budget):
    by_unit = {(tuple(unit["package"]), unit["context"]): unit for unit in units}
    reach = {}
    for consumer in consumers:
        identity = tuple(consumer["identity"])
        pending = [unit for unit in [(identity, "target"), (identity, "host")] if unit in by_unit]
        visited = {unit: True for unit in pending}
        found = {}
        for _ in range(len(by_unit) + 1):
            if not pending or not _cargo_solver_spend(budget, 1):
                break
            unit = pending.pop()
            found[unit[0]] = True
            for edge in by_unit[unit]["dependencies"]:
                child = (tuple(edge["package"]), edge["context"])
                if child not in visited and child in by_unit:
                    visited[child] = True
                    pending.append(child)
        reach[consumer["name"]] = [package for package in sorted(found) if not package[2].startswith("path+")]
    return reach

def _cargo_locked_sources_request(args, read):
    local = [{field: package[field] for field in ["name", "version", "source", "workspace_member", "proc_macro", "features", "dependencies"] if field in package} for package in args["packages"]]
    locked = [{field: package[field] for field in ["id", "name", "version", "source", "checksum", "dependencies"]} for package in args["locked"]]
    return defer_graph(
        key = _cargo_graph_name(args["ctx"], ["sources"]),
        after = sorted(read),
        read = read,
        implementation = "cargo_locked_sources",
        promises = {name: "cargo_source_set" for name in args["source_sets"].values()},
        args = {"ctx": {"label": {"name": args["ctx"]["label"]["name"]}, "_cargo_cache_root": args["ctx"].get("_cargo_cache_root")}, "source_sets": args["source_sets"], "consumers": [{"identity": consumer["identity"], "name": consumer["name"]} for consumer in args["consumers"]], "pending": args["pending"], "pinned": args["pinned"], "packages": local, "locked": locked, "roots": args["roots"], "resolver": args["resolver"], "host": args["host"], "target": args["target"]},
    )

def cargo_locked_sources(ctx):
    args = ctx["args"]
    registries = {}
    records = {}
    packages = list(args["packages"])
    for request in args["pending"]:
        text = _cargo_registry_body(ctx, request["producer"])
        if text == None:
            continue
        if not request["name"]:
            registries[request["source"]] = json_decode(text)
            continue
        versions = args["pinned"].get(_json_encode([request["source"], request["name"]]))
        if versions == None:
            continue
        for package in _cargo_registry_candidates(_cargo_registry_packages(text, request["source"], request["name"], max_work = 2000000, compact = True, versions = versions)):
            package = _cargo_registry_unpack(package)
            records[_cargo_solver_identity(package)] = package
            packages.append(package)
    checksums = {}
    for package in args["locked"]:
        source = package["source"]
        if source.startswith(("registry+", "sparse+")):
            checksums[(package["name"], package["version"], _cargo_registry_source(source, allow_invalid = True))] = package["checksum"]
    units = _cargo_locked_units(packages, args["locked"], args["roots"], args["resolver"], args["host"], args["target"]) or []
    sources = {}
    targets = []
    for consumer, reached in sorted(_cargo_locked_reach(units, args["consumers"], [4000000]).items()):
        deps = []
        for identity in reached:
            record = records.get(identity)
            registry = registries.get(identity[2])
            if record == None or registry == None or type(registry.get("dl")) != "string" or checksums.get(identity) != record["checksum"]:
                continue
            if identity not in sources:
                sources[identity] = _cargo_graph_source_target(args["ctx"], registry, record)
            deps.append("./" + sources[identity]["name"])
        targets.append({"name": args["source_sets"][consumer], "kind": "cargo_source_set", "deps": sorted(deps)})
    return {"targets": [sources[identity] for identity in sorted(sources)] + targets}

cargo_source_set = target_kind(
    docs = "Sources a Cargo lockfile pins for one workspace package's compile units, acquired while dependency selection is still being solved.",
    deps = [dep("deps", ["cargo_source"], "The locked source producers.")],
    providers = ["cargo_source_set"],
    capabilities = [capability("build", [])],
    examples = [example("cargo-registry-package", name = "Cargo registry package graph", use_when = "Acquire the sources a lockfile pins before their consumers are defined.")],
    impl = _cargo_graph_definitions_impl,
)
