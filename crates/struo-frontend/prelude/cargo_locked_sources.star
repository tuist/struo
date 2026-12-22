# Sources a lockfile already pins, acquired while selection is being solved.
#
# A lockfile names the version every dependency edge selects, so the settled
# version graph can be read from it instead of being solved. Activating
# features and platforms over that graph gives the compile units selection
# will reach, and their sources can start downloading at once. Selection still
# decides what is built: it requests each source by the same name, and a
# lockfile it cannot follow only means that some sources are requested later.

def _cargo_locked_selection(prepared, locked, budget, newest = False):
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
        pin = pins.get((package["name"], package["version"], "" if local else package["source"])) or (pins.get((package["name"], "", "")) if local else None)
        pinned = {}
        for id in pin["dependencies"] if pin != None else []:
            dependency = entries[id]
            pinned.setdefault(dependency["name"], {})[dependency["version"]] = True
        edges = []
        for slot, request in enumerate(dependencies):
            versions = known.get((request["name"], request["source"]), [])
            recorded = request["name"] in pinned or not newest
            if not request["source"].startswith("path+") and recorded:
                versions = [version for version in versions if version in pinned.get(request["name"], {})]
            if versions:
                comparators = _cargo_version_requirement(request["req"], allow_invalid = True)
                if comparators == None or not _cargo_solver_spend(budget, len(versions) * (1 + len(comparators))):
                    return None
                versions = [version for version in versions if _cargo_version_matches(comparators, _cargo_version_parse(version))]
            if len(versions) > 1 and newest:
                versions = [sorted(versions, key = lambda version: _cargo_version_key(_cargo_version_parse(version)))[-1]]
            if len(versions) == 1:
                edges.append({"slot": slot, "package": [request["name"], versions[0], request["source"]]})
        selection.append({"name": package["name"], "version": package["version"], "source": package["source"], "dependency_edges": edges})
    return {"packages": selection}

# The compile units of a workspace whose lockfile is followed exactly, or None
# when they cannot be told from the lockfile alone.
# `dev_units` adds the development dependencies `cargo test` compiles.
def _cargo_locked_units(packages, locked, roots, resolver, host, target, dev_units = True, max_work = 4000000, newest = False):
    budget = [max_work]
    prepared = _cargo_selection_packages(packages, budget)
    if prepared == None:
        return None
    selection = _cargo_locked_selection(prepared, locked, budget, newest)
    if selection == None:
        return None
    return _cargo_compile_contexts(prepared, selection, roots, resolver, host, target, dev_units, budget, partial = True)

# Build hierarchical `cargo_source_set` references over external compile units
# so each workspace consumer composes shared dependency sets instead of
# repeating the full transitive closure of `cargo_source` targets.
def _cargo_locked_compose(ctx, units, consumers, records, registries, checksums, sources, shared_sets, set_targets):
    by_unit = {(tuple(unit["package"]), unit["context"]): unit for unit in units}
    ext_units = {}
    ext_edges = {}
    for unit_key, unit in by_unit.items():
        if unit_key[0][2].startswith("path+"):
            continue
        ext_units[unit_key] = True
        edges = {}
        for edge in unit["dependencies"]:
            child = (tuple(edge["package"]), edge["context"])
            if child in by_unit and not child[0][2].startswith("path+") and child != unit_key:
                edges[child] = True
        ext_edges[unit_key] = edges
    ext_parent_count = {u: 0 for u in ext_units}
    for parent, children in ext_edges.items():
        for child in children:
            ext_parent_count[child] += 1
    consumer_direct = {}
    for consumer in consumers:
        identity = tuple(consumer["identity"])
        pending = [unit for unit in [(identity, "target"), (identity, "host")] if unit in by_unit]
        visited = {unit: True for unit in pending}
        direct = {}
        for _ in range(len(by_unit) + 1):
            if not pending:
                break
            unit_key = pending.pop()
            for edge in by_unit[unit_key]["dependencies"]:
                child = (tuple(edge["package"]), edge["context"])
                if child not in by_unit:
                    continue
                if child[0][2].startswith("path+"):
                    if child not in visited:
                        visited[child] = True
                        pending.append(child)
                else:
                    direct[child] = True
        consumer_direct[consumer["name"]] = direct
        for child in direct:
            ext_parent_count[child] = ext_parent_count.get(child, 0) + 1
    indeg = {u: 0 for u in ext_units}
    for parent, children in ext_edges.items():
        for child in children:
            indeg[child] += 1
    queue = [u for u in sorted(ext_units) if indeg[u] == 0]
    order = []
    head = 0
    for _ in range(len(ext_units)):
        if head >= len(queue):
            break
        cur = queue[head]
        head += 1
        order.append(cur)
        for child in ext_edges[cur]:
            indeg[child] -= 1
            if indeg[child] == 0:
                queue.append(child)
    refs_for = {}
    for idx in range(len(order) - 1, -1, -1):
        unit_key = order[idx]
        identity = unit_key[0]
        refs = []
        record = records.get(identity)
        registry = registries.get(identity[2])
        if record != None and registry != None and type(registry.get("dl")) == "string" and checksums.get(identity) == record["checksum"]:
            if identity not in sources:
                sources[identity] = _cargo_graph_source_target(ctx, registry, record)
            refs.append("./" + sources[identity]["name"])
        for child in ext_edges[unit_key]:
            child_refs = refs_for.get(child)
            if child_refs:
                refs.extend(child_refs)
        refs = sorted(_unique(refs))
        if not refs:
            continue
        if len(refs) == 1 or (ext_parent_count.get(unit_key, 0) <= 1 and len(refs) <= 12):
            refs_for[unit_key] = refs
            continue
        dep_key = tuple(refs)
        existing = shared_sets.get(dep_key)
        if existing == None:
            name = _cargo_graph_name(ctx, ["source_set", refs])
            shared_sets[dep_key] = "./" + name
            set_targets.append({"name": name, "kind": "cargo_source_set", "deps": refs})
            existing = "./" + name
        refs_for[unit_key] = [existing]
    consumer_deps = {}
    for consumer in consumers:
        refs = []
        for child in consumer_direct[consumer["name"]]:
            child_refs = refs_for.get(child)
            if child_refs:
                refs.extend(child_refs)
        consumer_deps[consumer["name"]] = sorted(_unique(refs))
    return consumer_deps

def _cargo_locked_sources_defer(args, pending, all_after, chunk = 0):
    batch = pending[:_CARGO_METADATA_READ_BATCH]
    rest = pending[_CARGO_METADATA_READ_BATCH:]
    read = {"./" + request["producer"]: (["body", "response.json", "cached-index"] if "uncached" in request else ["body", "response.json"]) for request in batch}
    after = all_after if all_after != None else sorted(read)
    key = _cargo_graph_name(args["ctx"], ["sources"] if chunk == 0 else ["sources", chunk])
    return defer_graph(
        key = key,
        after = after,
        read = read,
        implementation = "cargo_locked_sources",
        promises = {name: "cargo_source_set" for sets in args["source_sets"].values() for name in sets.values()},
        args = _cargo_pack_args(dict(args, pending = batch, pending_rest = rest, chunk = chunk)),
    )

def _cargo_locked_sources_request(args, read):
    local = [{field: package[field] for field in ["name", "version", "source", "workspace_member", "proc_macro", "features", "dependencies"] if field in package} for package in args["packages"]]
    locked = [{field: package[field] for field in ["id", "name", "version", "source", "checksum", "dependencies"]} for package in args["locked"]]
    base = {"ctx": {"label": {"name": args["ctx"]["label"]["name"]}, "_cargo_cache_root": args["ctx"].get("_cargo_cache_root"), "_cargo_materialize_sources": bool(_rust_attr(args["ctx"], "build_script_sources", {}))}, "source_sets": args["source_sets"], "consumers": [{"identity": consumer["identity"], "name": consumer["name"]} for consumer in args["consumers"]], "pinned": args["pinned"], "newest": args.get("lock_mode") != None, "packages": local, "locked": locked, "roots": args["roots"], "resolver": args["resolver"], "host": args["host"], "target": args["target"], "registries": {}, "records": []}
    return _cargo_locked_sources_defer(base, args["pending"], sorted(read), 0)

def cargo_locked_sources(ctx):
    args = _cargo_unpack_args(ctx["args"])
    inputs_index = _cargo_graph_inputs_index(ctx)
    registries = dict(args.get("registries") or {})
    records_list = list(args.get("records") or [])
    for request in args["pending"]:
        entry = _cargo_registry_body_entry(inputs_index, request["producer"])
        if entry == None:
            continue
        files, body_key = entry
        if not request["name"]:
            registries[request["source"]] = json_decode(files[body_key])
            continue
        versions = args["pinned"].get(_json_encode([request["source"], request["name"]]))
        if versions == None:
            continue
        for package in _cargo_registry_candidates(_cargo_registry_packages(files, request["source"], request["name"], max_work = 2000000, compact = True, versions = versions, text_key = body_key)):
            records_list.append(package)
    if args.get("pending_rest"):
        return {"targets": [], "deferred": [_cargo_locked_sources_defer(dict(args, registries = registries, records = records_list), args["pending_rest"], None, args.get("chunk", 0) + 1)]}
    records = {}
    packages = list(args["packages"])
    for package in records_list:
        package = _cargo_registry_unpack(package)
        records[_cargo_solver_identity(package)] = package
        packages.append(package)
    checksums = {}
    for package in args["locked"]:
        source = package["source"]
        if source.startswith(("registry+", "sparse+")):
            checksums[(package["name"], package["version"], _cargo_registry_source(source, allow_invalid = True))] = package["checksum"]
    sources = {}
    shared_sets = {}
    set_targets = []
    targets = []
    work = max(4000000, len(packages) * 32000)
    build_deps_by_consumer = {}
    for scope in ["build", "test"]:
        units = _cargo_locked_units(packages, args["locked"], args["roots"], args["resolver"], args["host"], args["target"], dev_units = scope == "test", max_work = work, newest = args.get("newest", False)) or []
        consumer_deps = _cargo_locked_compose(args["ctx"], units, args["consumers"], records, registries, checksums, sources, shared_sets, set_targets)
        for consumer, deps in sorted(consumer_deps.items()):
            if scope == "build":
                build_deps_by_consumer[consumer] = deps
                final_deps = deps
            else:
                build_deps = build_deps_by_consumer.get(consumer) or []
                test_set = {ref: True for ref in deps}
                if len(build_deps) >= 2 and all([ref in test_set for ref in build_deps]):
                    build_set = {ref: True for ref in build_deps}
                    extra = [ref for ref in deps if ref not in build_set]
                    final_deps = sorted(_unique(["./" + args["source_sets"][consumer]["build"]] + extra))
                else:
                    final_deps = deps
            targets.append({"name": args["source_sets"][consumer][scope], "kind": "cargo_source_set", "deps": final_deps})
    return {"targets": [sources[identity] for identity in sorted(sources)] + set_targets + targets}

cargo_source_set = target_kind(
    docs = "Sources a Cargo lockfile pins for one workspace package's compile units, acquired while dependency selection is still being solved.",
    deps = [dep("deps", ["cargo_source", "cargo_source_set"], "The locked source producers and child source sets.")],
    providers = ["cargo_source_set"],
    verbs = [verb("build", [])],
    examples = [example("cargo-registry-package", name = "Cargo registry package graph", use_when = "Acquire the sources a lockfile pins before their consumers are defined.")],
    impl = _cargo_graph_definitions_impl,
)
