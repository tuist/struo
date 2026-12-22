def _cargo_selection_packages(packages, budget):
    if not _cargo_solver_spend(budget, len(packages)):
        return None
    result = []
    for package in packages:
        dependencies = package.get("dependencies") or []
        if not _cargo_solver_spend(budget, len(package) + len(dependencies)):
            return None
        if "_registry_payload" in package:
            result.append(package)
            continue
        requests = []
        inactive_aliases = []
        for dependency in dependencies:
            alias = dependency["name"] if dependency.get("rename") == None else dependency["rename"]
            if dependency.get("kind") == "dev" and not package.get("workspace_member", False):
                if not _cargo_solver_spend(budget, len(alias)):
                    return None
                inactive_aliases.append(alias)
                continue
            if dependency.get("source") == None:
                fail("Cargo dependency `" + dependency["name"] + "` requires a filesystem-resolved path or pinned source before version selection")
            requests.append({
                "name": dependency["name"],
                "source": dependency["source"],
                "req": dependency.get("req", "*"),
                "any_version": dependency.get("any_version", False),
                "alias": alias,
                "rename": dependency.get("rename"),
                "features": dependency.get("features") or [],
                "default_features": dependency.get("uses_default_features", True),
                "optional": dependency.get("optional", False),
                "cargo_kind": dependency.get("kind"),
                "cargo_target": dependency.get("target"),
            })
        result.append(dict(package, dependencies = requests, inactive_dependency_aliases = inactive_aliases))
    return result

def _cargo_context_request(states, features, pending, identity, context, requested, defaults, reachable, unified, budget):
    key = (identity, context)
    feature_key = (identity, "unified" if unified else context)
    pool = features.setdefault(feature_key, {"requested": [], "defaults": False})
    if not _cargo_solver_spend(budget, len(pool["requested"]) + len(requested) + 1):
        return False
    for value in requested:
        if not _cargo_solver_spend(budget, len(value)):
            return False
    if not requested:
        merged = pool["requested"]
    elif not pool["requested"]:
        merged = sorted(_unique(requested))
    else:
        merged = sorted(_unique(pool["requested"] + requested))
    changed = merged != pool["requested"] or (defaults and not pool["defaults"])
    pool["requested"] = merged
    pool["defaults"] = pool["defaults"] or defaults
    previous = states.get(key)
    if previous == None:
        states[key] = {"package": list(identity), "context": context, "reachable": reachable, "features": [], "dependencies": []}
        pending.append(key)
    elif reachable and not previous["reachable"]:
        previous["reachable"] = True
        pending.append(key)
    if changed:
        for domain in (["host", "target"] if unified else [context]):
            if (identity, domain) in states:
                pending.append((identity, domain))
    return True

# `partial` reads a version graph that may lack edges or disagree with its
# manifests, such as one taken from a lockfile before selection has checked
# it. Whatever would otherwise fail returns None, and a dependency without an
# edge is left out.
def _cargo_compile_contexts(packages, selection, roots, resolver, host, target, dev_units, budget, partial = False, sliced = False):
    indexed = {_cargo_solver_identity(package): package for package in packages}
    chosen = {_cargo_solver_identity(package): package for package in selection["packages"]}
    if not _cargo_solver_spend(budget, len(chosen)):
        return None
    edges = {}
    by_key = {}
    for identity, package in chosen.items():
        edges[identity] = {edge["slot"]: tuple(edge["package"]) for edge in package["dependency_edges"]}
        by_key.setdefault((identity[0], identity[2]), []).append(identity)
    states = {}
    features = {}
    definitions = {}
    slotted_packages = {}
    pending = []
    unified = resolver == "1"
    selected_roots = {}
    for root in roots:
        if not _cargo_solver_spend(budget, 1):
            return None
        matches = by_key.get((root["name"], root["source"]), [])
        if sliced and not matches:
            continue
        if len(matches) != 1:
            if partial:
                return None
            fail("Cargo build root `" + root["name"] + "` must identify one selected workspace package")
        identity = matches[0]
        selected_roots[identity] = True
        context = "host" if indexed[identity].get("proc_macro", False) else "target"
        if not _cargo_context_request(states, features, pending, identity, context, root.get("features") or [], root.get("default_features", True), True, unified, budget):
            return None
        if context == "host" and not _cargo_context_request(states, features, pending, identity, "target", root.get("features") or [], root.get("default_features", True), False, unified, budget):
            return None
    for _ in range(max(0, budget[0]) + 1):
        if not pending:
            return [{key: value for key, value in states[unit].items() if key != "reachable"} for unit in sorted(states) if states[unit]["reachable"]]
        if not _cargo_solver_spend(budget, 1):
            return None
        identity, context = pending.pop()
        unit = states[(identity, context)]
        package = indexed[identity]
        pool = features[(identity, "unified" if unified else context)]
        active_slots = {}
        feature_slots = {}
        for slot, dependency in enumerate(package["dependencies"]):
            if not _cargo_solver_spend(budget, 1):
                return None
            kind = dependency.get("cargo_kind")
            platform = host if context == "host" or kind == "build" else target
            active = _cargo_platform_matches(dependency.get("cargo_target"), platform, budget)
            if active == None:
                return None
            selected = kind != "dev" or identity in selected_roots
            active = active and selected and (kind != "dev" or dev_units)
            if active or (unified and selected):
                feature_slots[slot] = True
            if active and (kind != "dev" or context == "target" or package.get("proc_macro", False)):
                active_slots[slot] = True
        slotted = slotted_packages.get(identity)
        if slotted == None:
            slotted = dict(package, dependencies = [dict(dep, slot = slot) for slot, dep in enumerate(package["dependencies"])])
            slotted_packages[identity] = slotted
        closure = _cargo_feature_closure(slotted, pool["requested"], default_features = pool["defaults"], budget = budget, active_slots = feature_slots, definitions = definitions)
        if closure["status"] != "resolved":
            if closure["status"] == "limit" or partial:
                return None
            fail(closure["diagnostic"]["message"])
        unit["features"] = closure["features"]
        unit["dependencies"] = []
        for dependency in closure["dependencies"]:
            kind = dependency.get("cargo_kind")
            active = dependency["slot"] in active_slots
            child = edges[identity].get(dependency["slot"])
            if child == None:
                if partial:
                    continue
                fail("Cargo feature activation requires a dependency absent from the settled version graph")
            if sliced and child not in indexed:
                continue
            domain = "host" if context == "host" or kind == "build" or indexed[child].get("proc_macro", False) else "target"
            if not _cargo_context_request(states, features, pending, child, domain, dependency["features"], dependency.get("default_features", True), unit["reachable"] and active, unified, budget):
                return None
            if active:
                unit["dependencies"].append({"slot": dependency["slot"], "package": list(child), "context": domain})
    return None

def _cargo_host_variants(units, budget):
    variants = {}
    for identity, context in units:
        unit = units[(identity, context)]
        other = units.get((identity, "host" if context == "target" else "target"))
        if not _cargo_solver_spend(budget, 1 + len(unit["features"]) + len(unit["dependencies"])):
            fail("Cargo host variant lowering exhausted its work budget")
        if other != None and (unit["features"] != other["features"] or [(edge["slot"], edge["package"]) for edge in unit["dependencies"]] != [(edge["slot"], edge["package"]) for edge in other["dependencies"]]):
            variants[identity] = True
    for _ in range(len(units)):
        previous = len(variants)
        for identity, context in units:
            if not _cargo_solver_spend(budget, 1 + len(units[(identity, context)]["dependencies"])):
                fail("Cargo host variant lowering exhausted its work budget")
            if context != "target" or identity in variants or (identity, "host") not in units:
                continue
            target_edges = {edge["slot"]: edge for edge in units[(identity, "target")]["dependencies"]}
            for edge in units[(identity, "host")]["dependencies"]:
                target_edge = target_edges.get(edge["slot"])
                if target_edge != None and target_edge["context"] != edge["context"] and tuple(edge["package"]) in variants:
                    variants[identity] = True
        if len(variants) == previous:
            break
    return variants

# `cargo build` leaves development dependencies out of feature resolution and
# `cargo test` folds them in, so a package can compile with other features or
# dependencies once tests join the build. Returns the packages whose libraries
# and binaries differ between `build_units` and `units`, directly or through a
# dependency that differs.
def _cargo_dev_variants(packages, build_units, units):
    kinds = {_cargo_solver_identity(package): [dependency.get("cargo_kind") for dependency in package.get("dependencies") or []] for package in packages}
    built = {(tuple(unit["package"]), unit["context"]): unit for unit in build_units}

    def edges(unit):
        slots = kinds[tuple(unit["package"])]
        return [(edge["slot"], tuple(edge["package"]), edge["context"]) for edge in unit["dependencies"] if slots[edge["slot"]] != "dev"]

    variants = {}
    for unit in units:
        other = built.get((tuple(unit["package"]), unit["context"]))
        if other != None and (unit["features"] != other["features"] or edges(unit) != edges(other)):
            variants[tuple(unit["package"])] = True
    for _ in range(len(units) + 1):
        previous = len(variants)
        for unit in units:
            identity = tuple(unit["package"])
            if identity not in variants and (identity, unit["context"]) in built and any([edge[1] in variants for edge in edges(unit)]):
                variants[identity] = True
        if len(variants) == previous:
            break
    return variants

def _cargo_resolve_manifest_graph(packages, roots, locked = [], resolver = "2", host = {}, target = {}, dev_units = False, max_work = 100000, max_steps = 10000, incompatible_rust_versions = None, rustc_version = None, metadata_available = None, validated_registry = False, workspace_root = None, git_patches = [], pin_policy = "native"):
    if resolver not in ["1", "2", "3"]:
        fail("unsupported Cargo resolver `" + resolver + "`")
    policy = incompatible_rust_versions if incompatible_rust_versions != None else ("fallback" if resolver == "3" else "allow")
    if policy not in ["allow", "fallback"]:
        fail("unsupported Cargo incompatible-rust-versions policy `" + str(policy) + "`")
    budget = [max_work]
    prepared = _cargo_selection_packages(packages, budget)
    if prepared == None:
        return _cargo_solver_failure("limit", {}, "Cargo manifest adaptation exhausted its work budget")
    selection_roots = []
    for package in prepared:
        if package.get("workspace_member", False):
            if not _cargo_solver_spend(budget, len(package.get("features") or {})):
                return _cargo_solver_failure("limit", {}, "Cargo workspace selection exhausted its work budget")
            selection_roots.append({"name": package["name"], "source": package["source"], "req": "=" + package["version"], "features": sorted(package.get("features") or {})})
    rust_versions = [p["rust_version"] for p in prepared if p.get("workspace_member", False) and p.get("rust_version") != None] if policy == "fallback" else []
    if policy == "fallback" and not rust_versions:
        if rustc_version != None:
            rust_versions = [rustc_version]
        elif any([p.get("rust_version") != None for p in prepared]):
            return _cargo_solver_failure("missing_rust_version", {}, "Cargo Rust-version fallback requires an observed compiler version when no workspace member declares rust-version")
    prepared_registry = {}
    def prepare_candidate(package):
        if "_registry_payload" not in package:
            return package
        normalized = _cargo_selection_packages([_cargo_registry_unpack(package)], budget)
        if normalized == None:
            return None
        prepared_registry[_cargo_solver_identity(package)] = normalized[0]
        return normalized[0]

    selection = _cargo_resolve_versions(selection_roots, prepared, locked = locked, max_steps = max_steps, local_packages = [p for p in packages if p["source"].startswith("path+")], activate_features = True, budget = budget, rust_versions = rust_versions, metadata_available = metadata_available, validated_registry = validated_registry, prepare_candidate = prepare_candidate, workspace_root = workspace_root, git_patches = git_patches, pin_policy = pin_policy)
    if selection["status"] != "resolved":
        return selection
    if prepared_registry:
        prepared = [prepared_registry.get(_cargo_solver_identity(package), package) for package in prepared]
    units = _cargo_compile_contexts(prepared, selection, roots, resolver, host, target, dev_units, budget)
    if units == None:
        return _cargo_solver_failure("limit", {}, "Cargo context activation exhausted its work budget")
    answer = {"status": "resolved", "packages": prepared, "selection": selection, "units": units}
    if dev_units:
        build_units = _cargo_compile_contexts(prepared, selection, roots, resolver, host, target, False, budget)
        if build_units == None:
            return _cargo_solver_failure("limit", {}, "Cargo context activation exhausted its work budget")
        answer["build_units"] = build_units
    return answer
