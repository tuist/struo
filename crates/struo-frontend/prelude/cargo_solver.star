# Selection over complete metadata with optional package-wide feature activation.
# Manifest normalization, platform contexts and metadata discovery are separate.
def _cargo_solver_identity(package):
    return (package["name"], package["version"], package["source"])

def _cargo_solver_request(request, activate_features = False):
    for field in ["features", "optional", "target", "kind", "default_features", "default-features"]:
        if field in request and (not activate_features or field in ["target", "kind", "default-features"]):
            fail("Cargo version selection requires already activated dependencies; normalize `" + field + "` before selection")
    return dict(request, comparators = _cargo_version_requirement(request.get("req", "*")))

def _cargo_solver_dependencies(requests, budget, charged_paths, activate_features, max_work):
    dependencies = []
    for slot, request in enumerate(requests):
        if not _cargo_solver_spend(budget, len(request.get("req", "*")) + len(request["name"]) + _cargo_solver_source_cost(request["source"], charged_paths)):
            return _cargo_solver_failure("limit", request, "Cargo version selection exhausted max_work=" + str(max_work))
        dependencies.append(dict(_cargo_solver_request(request, activate_features), slot = slot))
    return dependencies

def _cargo_solver_spend(budget, amount):
    budget[0] -= amount
    return budget[0] >= 0

def _cargo_solver_source_cost(source, charged_paths):
    if source.startswith("path+"):
        if source in charged_paths:
            return 1
        charged_paths[source] = True
    return len(source)

def _cargo_solver_version_matches(request, package, budget):
    if request.get("any_version", False):
        return True
    if not _cargo_solver_spend(budget, max(1, len(request["comparators"])) * (len(package["version"]) + len(request.get("req", "*")))):
        return False
    return _cargo_version_matches(request["comparators"], package["parsed"])

def _cargo_solver_candidates(request, parent, packages, state, locks, budget, blockers):
    retained = _cargo_retained_dependency(request, parent, locks, budget)
    if budget[0] < 0:
        return None
    candidates = []
    for package in packages.get((request["name"], request["source"]), []):
        if not _cargo_solver_spend(budget, 1):
            return None
        identity = package["identity"]
        if retained != None and identity != retained:
            continue
        if (package.get("yanked", False) and not package["locked"]) or not _cargo_solver_version_matches(request, package, budget):
            continue
        compatible = state["compatible"].get(package["activation"])
        if compatible != None and compatible != identity:
            blockers.append(compatible)
            continue
        linked = state["links"].get(package.get("links"))
        if package.get("links") and linked != None and linked != identity:
            blockers.append(linked)
            continue
        candidates.append(package)
    return None if budget[0] < 0 else sorted(candidates, key = lambda p: p["order"], reverse = True)

def _cargo_solver_activate(state, request, package, budget, activate_features, definitions, blockers):
    if not _cargo_solver_spend(budget, 1 + (len(package["dependencies"]) if package["identity"] not in state["selected"] else 0)):
        return "limit"
    state["edges"].append((request[0], request[1], package["identity"], request[2].get("cargo_kind")))
    first = package["identity"] not in state["selected"]
    if first:
        state["selected"][package["identity"]] = package
        state["chosen"][package["identity"]] = [((request[0], request[1]), blockers)]
        state["compatible"][package["activation"]] = package["identity"]
        if package.get("links"):
            state["links"][package["links"]] = package["identity"]
    if activate_features:
        previous = state["features"].get(package["identity"], {"requested": [], "defaults": False})
        incoming = request[2].get("features") or []
        if not _cargo_solver_spend(budget, len(previous["requested"]) + len(incoming)):
            return "limit"
        for values in [previous["requested"], incoming]:
            for value in values:
                if not _cargo_solver_spend(budget, len(value)):
                    return "limit"
        if not incoming:
            requested = previous["requested"]
        elif not previous["requested"]:
            requested = sorted(_unique(incoming))
        else:
            requested = sorted(_unique(previous["requested"] + incoming))
        defaults = previous["defaults"] or request[2].get("default_features", True)
        if not first and requested == previous["requested"] and defaults == previous["defaults"]:
            return "activated"
        closure = _cargo_feature_closure(package, requested, default_features = defaults, budget = budget, definitions = definitions)
        if closure["status"] != "resolved":
            return closure["status"]
        if not first:
            state["chosen"][package["identity"]].append(((request[0], request[1]), []))
        state["features"][package["identity"]] = {"requested": requested, "defaults": defaults, "enabled": closure["features"]}
        state["pending"].extend([(package["identity"], dep["slot"], dep) for dep in closure["dependencies"]])
    elif first:
        state["pending"].extend([(package["identity"], i, dep) for i, dep in enumerate(package["dependencies"])])
    return "activated"

# The pin that keeps every version of a package from answering `request`: the
# one the request itself is held to, or the one another request selected.
def _cargo_solver_blocking_pin(request, parent, packages, state, locks, budget):
    retained = _cargo_retained_dependency(request, parent, locks, budget)
    if retained != None:
        return retained
    for package in packages.get((request["name"], request["source"]), []):
        if package.get("yanked", False) or not _cargo_solver_version_matches(request, package, budget):
            continue
        for holder in [state["compatible"].get(package["activation"]), state["links"].get(package.get("links")) if package.get("links") else None]:
            if holder != None and holder != package["identity"] and state["selected"][holder]["locked"]:
                return holder
    return None

# The choices that rule out a request of `parent`: those that selected its
# `blockers`, those that selected `parent` and turned on its features, and
# whatever led to each of them. Any other choice can change without letting
# the request succeed.
def _cargo_solver_causes(state, parent, blockers, budget):
    causes = {}
    waiting = [(parent, True)] + [(blocker, False) for blocker in blockers]
    seen = {}
    for _ in range(2 * len(state["chosen"]) + 1):
        following = []
        for node in waiting:
            identity, features = node
            if identity == None or node in seen:
                continue
            seen[node] = True
            chosen = state["chosen"][identity]
            for key, others in chosen if features else chosen[:1]:
                if not _cargo_solver_spend(budget, 1):
                    return causes
                causes[key] = True
                following.append((key[0], True))
                following.extend([(other, False) for other in others])
        if not following:
            break
        waiting = following
    return causes

# Returns to the latest choice among `causes` that has a version left to try.
# Without causes, that is the latest choice.
def _cargo_solver_backjump(frames, bindings, causes):
    for _ in range(len(frames)):
        frame = frames.pop()
        bindings.pop(frame["key"])
        if causes != None:
            if frame["key"] not in causes:
                continue
            frame["causes"].update(causes)
        else:
            frame["unexplained"] = True
        if frame["remaining"]:
            bindings[frame["key"]] = frame["remaining"].pop()
            frames.append(frame)
            return True
        causes = None if frame["unexplained"] else {key: True for key in frame["causes"] if key != frame["key"]}
    return False

def _cargo_solver_state(initial):
    return {"selected": {}, "chosen": {}, "pending": list(initial), "edges": [], "compatible": {}, "links": {}, "features": {}, "metadata": {}}

def _cargo_git_canonical_url(url):
    cleaned = url.removeprefix("git+").partition("#")[0].partition("?")[0]
    scheme, separator, rest = cleaned.partition("://")
    if separator:
        authority, slash, path = rest.partition("/")
        cleaned = scheme.lower() + "://" + authority.lower() + (slash + path if slash else "")
    cleaned = cleaned.rstrip("/")
    if cleaned.endswith(".git"):
        cleaned = cleaned[:-4].rstrip("/")
    return cleaned

def _cargo_patch_lookup(table, name, source):
    entries = list(table.get((name, source)) or [])
    if source.startswith("git+"):
        canonical = "git-patch+" + _cargo_git_canonical_url(source)
        for item in table.get((name, canonical)) or []:
            if item not in entries:
                entries.append(item)
    return entries

def _cargo_solver_metadata_request(state):
    requests = state["metadata"].values()
    first = requests[0]
    if first["source"].startswith("git+"):
        return {"status": "needs_metadata", "request": first, "requests": [request for request in requests if request["source"].startswith("git+")]}
    return {"status": "needs_metadata", "request": first, "requests": [request for request in requests if request["source"] == first["source"]]}

def _cargo_solver_result(state, budget):
    if not _cargo_solver_spend(budget, len(state["selected"]) + len(state["edges"])):
        return None
    dependencies = {identity: {} for identity in state["selected"]}
    cycle_dependencies = {identity: {} for identity in state["selected"]}
    slots = {identity: {} for identity in state["selected"]}
    roots = []
    for parent, slot, child, kind in state["edges"]:
        if parent == None:
            roots.append((slot, child))
        else:
            dependencies[parent][child] = True
            slots[parent][slot] = child
            if kind != "dev":
                cycle_dependencies[parent][child] = True
    counts = {identity: len(deps) for identity, deps in cycle_dependencies.items()}
    users = {identity: [] for identity in dependencies}
    for parent, deps in cycle_dependencies.items():
        for child in deps:
            users[child].append(parent)
    ready = [identity for identity, count in counts.items() if not count]
    for _ in range(len(counts)):
        if not ready:
            return None
        for parent in users[ready.pop()]:
            counts[parent] -= 1
            if not counts[parent]:
                ready.append(parent)
    packages = []
    for identity in sorted(state["selected"]):
        package = {"name": identity[0], "version": identity[1], "source": identity[2], "dependencies": [list(d) for d in sorted(dependencies[identity])]}
        package["dependency_edges"] = [{"slot": slot, "package": list(child)} for slot, child in sorted(slots[identity].items())]
        if identity in state["features"]:
            package["features"] = state["features"][identity]["enabled"]
        packages.append(package)
    return {
        "status": "resolved",
        "roots": [list(identity) for _, identity in sorted(roots)],
        "packages": packages,
    }

def _cargo_solver_failure(status, request, message):
    return {"status": status, "diagnostic": {"code": "cargo.resolve." + status, "target": request.get("name", ""), "attribute": "dependencies", "message": message, "repairs": []}}

def _cargo_resolve_versions(roots, packages, locked = [], max_steps = 10000, max_work = 100000, activate_features = False, local_packages = None, dev_deps = True, budget = None, rust_versions = [], metadata_available = None, validated_registry = False, prepare_candidate = None, workspace_root = None, git_patches = [], pin_policy = "native"):
    budget = [max_work] if budget == None else budget
    if not _cargo_solver_spend(budget, len(packages) + len(roots) + len(locked) + len(rust_versions)):
        return _cargo_solver_failure("limit", {}, "Cargo version selection exhausted max_work=" + str(max_work))
    compilers = []
    for text in rust_versions:
        if not _cargo_solver_spend(budget, len(text)):
            return _cargo_solver_failure("limit", {}, "Cargo Rust-version preferences exhausted their work budget")
        version = _cargo_rust_version(text, compiler = True)
        compilers.append(dict(version, numbers = [n if n != None else 0 for n in version["numbers"]], pre = [], build = []))
    for package in locked:
        if package.get("lock_replacements_flattened", False):
            fail("Cargo lock retention requires original replacement nodes; read the lock with retain_replacements = True")
    charged_paths = {}
    if local_packages != None:
        locked = _cargo_lock_bind_paths(locked, local_packages, budget, charged_paths, workspace_root)
        if locked == None:
            return _cargo_solver_failure("limit", {}, "Cargo lock path binding exhausted max_work=" + str(max_work))
    pins = {}
    for package in locked:
        identity = _cargo_solver_identity(package)
        if not _cargo_solver_spend(budget, len(identity[0]) + len(identity[1]) + _cargo_solver_source_cost(identity[2], charged_paths)):
            return _cargo_solver_failure("limit", {}, "Cargo version selection exhausted max_work=" + str(max_work))
        pins[identity] = True
    indexed = {}
    identities = {}
    patched = {}
    for package in packages:
        for source in package.get("patch_sources") or []:
            patched.setdefault((package["name"], source), []).append(package["source"])
    pending_git_patches = {}
    for patch in git_patches:
        pending_git_patches.setdefault((patch["name"], patch["patched_source"]), []).append(patch["source"])
    for package in packages:
        identity = _cargo_solver_identity(package)
        if not _cargo_solver_spend(budget, len(identity[0]) + len(identity[1]) + _cargo_solver_source_cost(identity[2], charged_paths) + len(package.get("links") or "") + len(package.get("dependencies", []))):
            return _cargo_solver_failure("limit", {}, "Cargo version selection exhausted max_work=" + str(max_work))
        if identity in identities:
            fail("duplicate Cargo solver package `" + str(identity) + "`")
        identities[identity] = package
        dependencies = None
        if not validated_registry or not package["source"].startswith(("registry+", "sparse+")):
            dependencies = _cargo_solver_dependencies(package.get("dependencies", []), budget, charged_paths, activate_features, max_work)
            if budget[0] < 0:
                return dependencies
        candidate = dict(package, identity = identity, parsed = _cargo_version_parse(package["version"]), locked = identity in pins, dependencies = dependencies)
        candidate["activation"] = (package["name"], package["source"], _cargo_version_compatibility(candidate["parsed"]))
        compatible = len(compilers)
        rust_version = package.get("rust_version")
        if rust_version != None:
            if not _cargo_solver_spend(budget, len(rust_version) + len(compilers)):
                return _cargo_solver_failure("limit", {}, "Cargo Rust-version preferences exhausted their work budget")
            required = _cargo_rust_version(rust_version)
            compatible = len([compiler for compiler in compilers if _cargo_version_comparator_matches("^", required, compiler)])
        candidate["order"] = (candidate["locked"], compatible, _cargo_version_key(candidate["parsed"]), package["version"])
        indexed.setdefault((package["name"], package["source"]), []).append(candidate)
    initial = []
    for i, request in enumerate(roots):
        if not _cargo_solver_spend(budget, len(request.get("req", "*")) + len(request["name"]) + _cargo_solver_source_cost(request["source"], charged_paths)):
            return _cargo_solver_failure("limit", request, "Cargo version selection exhausted max_work=" + str(max_work))
        initial.append((None, i, _cargo_solver_request(request, activate_features)))
    if pin_policy == "native":
        locks = _cargo_retained_locks([request[2] for request in initial], locked, budget, charged_paths, local_packages = local_packages, dev_deps = dev_deps)
    else:
        locks = _cargo_pinned_locks(locked, budget, local_packages)
    if locks == None:
        return _cargo_solver_failure("limit", {}, "Cargo lock retention exhausted max_work=" + str(max_work))
    state = _cargo_solver_state(initial)
    definitions = {}
    frames = []
    bindings = {}
    last_request = {}
    backtracked = False
    released = None
    causes = None
    for _ in range(max_steps):
        if released != None:
            # Drop only the pin in the way and select again, so no other
            # package moves.
            _cargo_release_pin(locks, released)
            for package in indexed.get((released[0], released[2]), []):
                if package["identity"] == released:
                    package["locked"] = False
                    package["order"] = (False,) + package["order"][1:]
            if not _cargo_solver_spend(budget, len(initial)):
                return _cargo_solver_failure("limit", last_request, "Cargo version selection exhausted max_work=" + str(max_work))
            released = None
            frames = []
            bindings = {}
            state = _cargo_solver_state(initial)
        if state == None:
            backtracked = True
            if not _cargo_solver_backjump(frames, bindings, causes):
                return _cargo_solver_failure("conflict", last_request, "no compatible Cargo package graph in supplied metadata for `" + last_request.get("name", "") + "`")
            causes = None
            if not _cargo_solver_spend(budget, len(initial)):
                return _cargo_solver_failure("limit", last_request, "Cargo version selection exhausted max_work=" + str(max_work))
            # Replay decisions rather than retaining a graph snapshot per branch.
            state = _cargo_solver_state(initial)
            continue
        if not state["pending"]:
            if state["metadata"]:
                return _cargo_solver_metadata_request(state)
            result = _cargo_solver_result(state, budget)
            if budget[0] < 0:
                return _cargo_solver_failure("limit", last_request, "Cargo version selection exhausted max_work=" + str(max_work))
            if result != None:
                # A search that never backtracked took the best candidate of
                # every request, so no other candidate changes its answer.
                return dict(result, backtracked = backtracked)
            state = None
            continue
        request = state["pending"].pop()
        last_request = request[2]
        # As in Cargo, a `[patch]` package whose version matches the request
        # replaces the patched source's candidates; otherwise the patched
        # source answers as usual.
        missing_patch = False
        if metadata_available != None:
            for patch_source in _cargo_patch_lookup(pending_git_patches, last_request["name"], last_request["source"]):
                if (None, patch_source) not in metadata_available:
                    missing = {"name": last_request["name"], "source": patch_source}
                    if not _cargo_solver_spend(budget, 1 + len(missing["name"]) + len(missing["source"])):
                        return _cargo_solver_failure("limit", last_request, "Cargo metadata discovery exhausted its work budget")
                    state["metadata"].setdefault((None, patch_source), missing)
                    missing_patch = True
        if missing_patch:
            continue
        candidates = []
        blockers = []
        for source in _cargo_patch_lookup(patched, last_request["name"], last_request["source"]):
            found = _cargo_solver_candidates(dict(last_request, source = source), request[0], indexed, state, locks, budget, blockers)
            if found == None:
                return _cargo_solver_failure("limit", last_request, "Cargo version selection exhausted max_work=" + str(max_work))
            candidates.extend(found)
        if not candidates:
            if metadata_available != None and not last_request["source"].startswith("path+") and (last_request["name"], last_request["source"]) not in metadata_available and (None, last_request["source"]) not in metadata_available:
                missing = {"name": last_request["name"], "source": last_request["source"]}
                if not last_request["source"].startswith(("registry+", "sparse+", "git+")):
                    return _cargo_solver_metadata_request(state) if state["metadata"] else {"status": "needs_metadata", "request": missing, "requests": [missing]}
                if not _cargo_solver_spend(budget, 1 + len(missing["name"]) + len(missing["source"])):
                    return _cargo_solver_failure("limit", last_request, "Cargo metadata discovery exhausted its work budget")
                meta_key = (None, missing["source"]) if missing["source"].startswith("git+") else (missing["name"], missing["source"])
                state["metadata"].setdefault(meta_key, missing)
                continue
            candidates = _cargo_solver_candidates(last_request, request[0], indexed, state, locks, budget, blockers)
            if candidates == None:
                return _cargo_solver_failure("limit", last_request, "Cargo version selection exhausted max_work=" + str(max_work))
        key = (request[0], request[1])
        if key in bindings:
            candidates = [p for p in candidates if p["identity"] == bindings[key]]
        if not candidates:
            if state["metadata"]:
                return _cargo_solver_metadata_request(state)
            if pin_policy == "release":
                released = _cargo_solver_blocking_pin(last_request, request[0], indexed, state, locks, budget)
                if budget[0] < 0:
                    return _cargo_solver_failure("limit", last_request, "Cargo version selection exhausted max_work=" + str(max_work))
                if released != None:
                    continue
            causes = _cargo_solver_causes(state, request[0], blockers, budget)
            state = None
            continue
        package = candidates.pop(0)
        if candidates and key not in bindings:
            frames.append({"key": key, "remaining": [p["identity"] for p in reversed(candidates)], "causes": _cargo_solver_causes(state, request[0], blockers, budget), "unexplained": False})
            bindings[key] = package["identity"]
        if package["dependencies"] == None:
            identity = package["identity"]
            metadata = identities[identity]
            if prepare_candidate != None:
                metadata = prepare_candidate(metadata)
                if metadata == None:
                    return _cargo_solver_failure("limit", last_request, "Cargo manifest adaptation exhausted its work budget")
                package["features"] = metadata.get("features", {})
                package["inactive_dependency_aliases"] = metadata.get("inactive_dependency_aliases", [])
            dependencies = _cargo_solver_dependencies(metadata.get("dependencies", []), budget, charged_paths, activate_features, max_work)
            if budget[0] < 0:
                return dependencies
            package["dependencies"] = dependencies
        activation = _cargo_solver_activate(state, request, package, budget, activate_features, definitions, blockers)
        if activation == "limit":
            return _cargo_solver_failure("limit", last_request, "Cargo version selection exhausted max_work=" + str(max_work))
        if activation == "conflict":
            if state["metadata"]:
                return _cargo_solver_metadata_request(state)
            if pin_policy == "release" and package["locked"]:
                released = package["identity"]
                continue
            state = None
    return _cargo_solver_failure("limit", last_request, "Cargo version selection exhausted max_steps=" + str(max_steps) + "; increase the explicit search budget")
