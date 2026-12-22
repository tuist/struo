def _cargo_lock_rebind_reference(reference, by_name, budget, charged_paths):
    candidates = by_name.get(reference["name"], [])
    if not _cargo_solver_spend(budget, len(candidates)):
        return None
    matches = []
    for package in candidates:
        if not _cargo_solver_spend(budget, len(package["name"]) + len(package["version"]) + _cargo_solver_source_cost(package["source"], charged_paths)):
            return None
        if (not reference["version"] or package["version"] == reference["version"]) and not reference["source"]:
            matches.append(package)
    if not reference["version"] and len(_unique([p["version"] for p in matches])) > 1:
        return None
    paths = [p for p in matches if not p["source"]]
    matches = paths if paths else matches
    return matches[0]["id"] if len(matches) == 1 else None

def _cargo_lock_bind_paths(locked, packages, budget, charged_paths, workspace_root):
    if not _cargo_solver_spend(budget, len(locked) + len(packages)):
        return None
    workspace_source = "path+" + workspace_root.rstrip("/") if workspace_root != None else None
    workspace_prefix = workspace_source + "/" if workspace_source != None else None
    prefix_cost = len(workspace_source) if workspace_source != None else 0
    paths = {}
    for package in packages:
        source = package["source"]
        if workspace_prefix != None and source not in charged_paths and (source == workspace_source or source.startswith(workspace_prefix)):
            source_cost = prefix_cost + max(1, len(source) - len(workspace_source))
            prefix_cost = 0
            charged_paths[source] = True
        else:
            source_cost = _cargo_solver_source_cost(source, charged_paths)
        if not _cargo_solver_spend(budget, len(package["name"]) + len(package["version"]) + source_cost):
            return None
        versions = paths.setdefault(package["name"], {})
        previous = versions.get(package["version"])
        if previous != None and previous != source:
            fail("mutable Cargo packages with the same name and version require distinct native lock identities")
        versions[package["version"]] = source
    sources = {}
    removed_ids = {}
    by_name = {}
    for package in locked:
        identity = _cargo_solver_identity(package)
        if not _cargo_solver_spend(budget, len(identity[0]) + len(identity[1]) + _cargo_solver_source_cost(identity[2], charged_paths) + len(package.get("id", ""))):
            return None
        source = package["source"]
        if not source:
            versions = paths.get(package["name"], {})
            source = versions.values()[0] if len(versions) == 1 else versions.get(package["version"])
        sources[identity] = source
        if source == None and "id" in package:
            removed_ids[package["id"]] = True
        if source != None:
            by_name.setdefault(package["name"], []).append(package)
    result = []
    for package in locked:
        source = sources[_cargo_solver_identity(package)]
        if source == None:
            continue
        dependencies = package.get("dependencies") or []
        references = package.get("lock_references") or []
        if not _cargo_solver_spend(budget, len(package) + len(dependencies) + len(references)):
            return None
        rebound = {}
        for previous, value in (references if removed_ids else []):
            if not _cargo_solver_spend(budget, len(previous) + len(value["name"]) + len(value["version"]) + _cargo_solver_source_cost(value["source"], charged_paths)):
                return None
            if previous in removed_ids:
                replacement = _cargo_lock_rebind_reference(value, by_name, budget, charged_paths)
                if budget[0] < 0:
                    return None
                if replacement != None:
                    rebound[previous] = replacement
        bound = []
        for dependency in dependencies:
            if type(dependency) == "string":
                if not _cargo_solver_spend(budget, len(dependency)):
                    return None
                if dependency not in removed_ids:
                    bound.append(dependency)
                elif dependency in rebound:
                    bound.append(rebound[dependency])
            else:
                if len(dependency) != 3:
                    fail("Cargo lock dependencies require normalized package identities")
                if not _cargo_solver_spend(budget, len(dependency[0]) + len(dependency[1]) + _cargo_solver_source_cost(dependency[2], charged_paths)):
                    return None
                mapped = sources.get(tuple(dependency), dependency[2])
                if mapped != None:
                    bound.append([dependency[0], dependency[1], mapped])
        result.append(dict(package, source = source, dependencies = bound))
    return result

def _cargo_lock_manifest_requests(packages, dev_deps, budget, charged_paths):
    if not _cargo_solver_spend(budget, len(packages)):
        return None
    by_source = {}
    pending = []
    visited = {}
    requests = []
    for package in packages:
        if not _cargo_solver_spend(budget, _cargo_solver_source_cost(package["source"], charged_paths) + len(package["name"]) + len(package["version"])):
            return None
        if package["source"] in by_source:
            fail("multiple mutable Cargo manifests have source `" + package["source"] + "`")
        by_source[package["source"]] = package
        if package.get("workspace_member", False):
            pending.append(package)
            visited[package["source"]] = True
    for _ in range(len(packages)):
        if not pending:
            break
        package = pending.pop()
        dependencies = package.get("dependencies") or []
        if not _cargo_solver_spend(budget, len(dependencies)):
            return None
        for dependency in dependencies:
            if not _cargo_solver_spend(budget, len(dependency["name"]) + _cargo_solver_source_cost(dependency.get("source") or "", charged_paths) + len(dependency.get("req", "*"))):
                return None
            dev = dependency.get("kind") == "dev"
            if (dev and not dev_deps) or (not package.get("workspace_member", False) and (dev or dependency.get("optional", False))):
                continue
            local = by_source.get(dependency["source"])
            if local != None:
                if local["source"] not in visited:
                    visited[local["source"]] = True
                    pending.append(local)
            else:
                requests.append(dict(dependency, comparators = _cargo_version_requirement(dependency.get("req", "*"))))
    return {"requests": requests, "by_source": by_source}

def _cargo_retained_locks(roots, locked, budget, charged_paths, local_packages = None, dev_deps = True):
    by_identity = {}
    by_name = {}
    by_source = {}
    ids = {}
    for package in locked:
        identity = _cargo_solver_identity(package)
        if not _cargo_solver_spend(budget, len(package) + len(package.get("id", "")) + len(package.get("dependencies", []))):
            return None
        if identity in by_identity:
            fail("duplicate Cargo lock identity `" + str(identity) + "`")
        record = dict(package, identity = identity, parsed = _cargo_version_parse(package["version"]))
        record["order"] = _cargo_version_key(record["parsed"])
        by_identity[identity] = record
        by_name.setdefault(package["name"], []).append(record)
        by_source.setdefault(package["source"], []).append(identity)
        if "id" in package:
            ids[package["id"]] = identity
    for package in by_identity.values():
        dependencies = []
        for dependency in package.get("dependencies", []):
            if type(dependency) == "string":
                if not _cargo_solver_spend(budget, len(dependency)):
                    return None
                identity = ids.get(dependency)
            else:
                if len(dependency) != 3:
                    fail("Cargo lock dependencies require normalized package identities")
                if not _cargo_solver_spend(budget, len(dependency[0]) + len(dependency[1]) + _cargo_solver_source_cost(dependency[2], charged_paths)):
                    return None
                identity = tuple(dependency)
            if identity not in by_identity:
                fail("Cargo lock dependency has no package `" + str(dependency) + "`")
            dependencies.append(identity)
        package["dependencies"] = sorted(dependencies, key = lambda identity: (identity[0], by_identity[identity]["order"], identity[2]))
    pending = []
    poisoned = {}
    manifests = _cargo_lock_manifest_requests(local_packages, dev_deps, budget, charged_paths) if local_packages != None else {"requests": roots, "by_source": {}}
    if manifests == None:
        return None
    for request in manifests["requests"]:
        if request["source"] in poisoned:
            continue
        matched = False
        for package in by_name.get(request["name"], []):
            if not _cargo_solver_spend(budget, 1):
                return None
            if _cargo_solver_version_matches(request, package, budget):
                matched = True
                break
        if budget[0] < 0:
            return None
        if not matched and request["source"] not in poisoned:
            poisoned[request["source"]] = True
            pending.extend(by_source.get(request["source"], []))
    avoided = {identity: True for identity in pending}
    for _ in range(len(by_identity)):
        if not pending:
            break
        identity = pending.pop()
        if not _cargo_solver_spend(budget, 1):
            return None
        for dependency in by_identity[identity]["dependencies"]:
            if dependency not in avoided:
                avoided[dependency] = True
                pending.append(dependency)
    for identity in by_identity:
        if not _cargo_solver_spend(budget, 1):
            return None
        local = manifests["by_source"].get(identity[2])
        if local != None and _cargo_solver_identity(local) != identity:
            avoided[identity] = True
    retained = {identity: package for identity, package in by_identity.items() if identity not in avoided}
    grouped = {}
    by_parent = {}
    for identity, package in retained.items():
        grouped.setdefault((identity[0], identity[2]), []).append(package)
        if not _cargo_solver_spend(budget, len(package["dependencies"])):
            return None
        edges = {}
        for child in package["dependencies"]:
            if child in retained:
                edges.setdefault((child[0], child[2]), []).append(retained[child])
        if edges:
            by_parent[identity] = edges
    return {"by_parent": by_parent, "by_key": {key: sorted(values, key = lambda p: p["order"]) for key, values in grouped.items()}}

# Pins as `struo.lock` states them. A request takes the version its parent
# records, or else the highest pinned version it accepts.
def _cargo_pinned_locks(locked, budget, local_packages):
    local = {package["source"]: _cargo_solver_identity(package) for package in local_packages or []}
    records = {}
    by_key = {}
    for package in locked:
        if not _cargo_solver_spend(budget, 1 + len(package.get("dependencies") or [])):
            return None
        if package["source"].startswith("path+"):
            continue
        parsed = _cargo_version_parse(package["version"])
        record = {"identity": _cargo_solver_identity(package), "parsed": parsed, "version": package["version"], "order": _cargo_version_key(parsed)}
        records[package["id"]] = record
        by_key.setdefault((package["name"], package["source"]), []).append(record)
    newest_first = lambda values: sorted(values, key = lambda record: record["order"], reverse = True)
    by_parent = {}
    for package in locked:
        parent = local.get(package["source"]) if package["source"].startswith("path+") else _cargo_solver_identity(package)
        edges = {}
        for dependency in package.get("dependencies") or []:
            child = records.get(dependency)
            if child != None:
                edges.setdefault((child["identity"][0], child["identity"][2]), []).append(child)
        if edges and parent != None:
            by_parent[parent] = {key: newest_first(values) for key, values in edges.items()}
    return {"by_parent": by_parent, "by_key": {key: newest_first(values) for key, values in by_key.items()}}

def _cargo_release_pin(locks, identity):
    key = (identity[0], identity[2])
    for table in [locks["by_key"]] + list(locks["by_parent"].values()):
        if key in table:
            table[key] = [record for record in table[key] if record["identity"] != identity]

def _cargo_retained_dependency(request, parent, locks, budget):
    key = (request["name"], request["source"])
    previous = locks["by_parent"].get(parent)
    if previous != None:
        for package in previous.get(key, []):
            if not _cargo_solver_spend(budget, 1):
                return None
            if _cargo_solver_version_matches(request, package, budget):
                return package["identity"]
    for package in locks["by_key"].get(key, []):
        if not _cargo_solver_spend(budget, 1):
            return None
        if _cargo_solver_version_matches(request, package, budget):
            return package["identity"]
    return None
