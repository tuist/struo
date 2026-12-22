_CARGO_STRUO_LOCK = "crates"

# The table of a workspace member. Every other table is named by a version.
_CARGO_STRUO_LOCK_MEMBER = "member"

def _cargo_pin(name, version = ""):
    return name + ("@" + version if version else "")

# Reads pins in the shape `_cargo_lock_packages` gives. `dependencies` holds
# only the choices the files record.
def _cargo_struo_lock_packages(ctx, pins):
    packages = []
    for name, tables in pins.items():
        for table, entry in tables.items():
            version = "" if table == _CARGO_STRUO_LOCK_MEMBER else table
            source = entry.get("source") or (_CARGO_CRATES_IO_SOURCES[0] if version else "")
            checksum = entry.get("sha256")
            if version and not source.startswith("git+") and not _cargo_lock_is_hex(checksum or "", [64]):
                fail(struo_lock_path(ctx, _CARGO_STRUO_LOCK) + "/" + name + ".toml: `" + version + "` has no sha256")
            packages.append({"id": _cargo_pin(name, version), "name": name, "version": version, "source": source, "checksum": checksum, "dependencies": entry.get("uses") or [], "lock_references": []})
    return packages

def _cargo_struo_lock_files(selected, prepared, checksums):
    chosen = {}
    by_key = {}
    records = {}
    for package in selected:
        identity = _cargo_solver_identity(package)
        parsed = _cargo_version_parse(package["version"])
        records[identity] = {"identity": identity, "version": package["version"], "parsed": parsed, "order": _cargo_version_key(parsed)}
        by_key.setdefault((identity[0], identity[2]), []).append(records[identity])
    by_key = {key: sorted(values, key = lambda record: record["order"], reverse = True) for key, values in by_key.items()}
    requests = {_cargo_solver_identity(package): package["dependencies"] for package in prepared if _cargo_solver_identity(package) in records}
    entries = []
    pinned = {}
    for package in selected:
        identity = _cargo_solver_identity(package)
        local = identity[2].startswith("path+")
        edges = []
        for edge in package["dependency_edges"]:
            child = tuple(edge["package"])
            if not child[2].startswith("path+"):
                request = requests[identity][edge["slot"]]
                edges.append((dict(request, source = child[2], comparators = _cargo_version_requirement(request["req"])), child))
        budget = [1000000]
        uses = {}
        for request, child in edges:
            if _cargo_retained_dependency(request, None, {"by_parent": {}, "by_key": by_key}, budget) != child:
                uses[child] = True
        own = {}
        for child in uses:
            own.setdefault((child[0], child[2]), []).append(records[child])
        own = {key: sorted(values, key = lambda record: record["order"], reverse = True) for key, values in own.items()}
        for request, child in edges:
            if _cargo_retained_dependency(request, identity, {"by_parent": {identity: own}, "by_key": by_key}, budget) != child:
                fail("struo.lock cannot record which `" + child[0] + "` version `" + identity[0] + "` uses, because two of its requests accept the same versions")
        fields = {}
        if local and not uses:
            continue
        pin = _cargo_pin(identity[0], "" if local else identity[1])
        if pin in pinned:
            fail("struo.lock cannot pin `" + pin + "` from two sources yet")
        pinned[pin] = True
        if not local:
            if identity[2] != _CARGO_CRATES_IO_SOURCES[0]:
                fields["source"] = identity[2]
            if checksums.get(identity):
                fields["sha256"] = checksums[identity]
            elif not identity[2].startswith("git+"):
                fail("Cargo registry package `" + identity[0] + "@" + identity[1] + "` has no checksum")
        if uses:
            fields["uses"] = sorted([_cargo_pin(child[0], child[1]) for child in uses])
        entries.append(((identity[0], local, records[identity]["order"]), _CARGO_STRUO_LOCK_MEMBER if local else identity[1], fields))
    return struo_lock_files([(order[0], table, fields) for order, table, fields in sorted(entries, key = lambda entry: entry[0])])

# Drops the pins `struo lock --update` names. An exact version becomes a pin
# itself, so selection starts from it.
def _cargo_struo_lock_update(locked, update):
    if "*" in update:
        return []
    for item in update:
        name, _, version = item.partition("@")
        line = _cargo_version_compatibility(_cargo_version_parse(version)) if version else None
        kept = []
        source = _CARGO_CRATES_IO_SOURCES[0]
        for package in locked:
            moves = package["name"] == name and package["source"] and (line == None or _cargo_version_compatibility(_cargo_version_parse(package["version"])) == line)
            if moves:
                source = package["source"]
            else:
                kept.append(package)
        if version:
            if source.startswith("git+"):
                _diagnostic_fail("lock.update", "lock", "`" + name + "` comes from Git, so an exact version cannot select it", "Change its rev, tag or branch in Cargo.toml, or run `struo lock --update " + name + "`.")
            kept.append({"id": _cargo_pin(name, version), "name": name, "version": version, "source": source, "checksum": None, "dependencies": [], "lock_references": []})
        locked = kept
    return locked

def _cargo_struo_lock_target(ctx, files, notes = []):
    return {"name": ctx["label"]["name"] + "_proposal", "kind": "lock_proposal", "attrs": {"files": files, "notes": notes}}

def _cargo_struo_lock_output(args, answer):
    selected = answer["selection"]["packages"]
    identities = {_cargo_solver_identity(package): True for package in selected}
    versions = {(name, version): True for name, version, _ in identities}
    for item in args["locking"]["update"]:
        name, _, version = item.partition("@")
        if version and (name, version) not in versions:
            _diagnostic_fail("lock.update", "lock", "`" + name + "` cannot move to " + version + ": the registry has no such version, or a manifest or another crate does not accept it", "Change the requirement in Cargo.toml, or run `struo lock --update " + name + "` for the newest accepted version.")
    sources = {source.partition("#")[0]: True for _, _, source in identities}
    for patch in args.get("git_patches") or []:
        if _json_encode([patch["source"], "git"]) in args["seen"] and patch["source"].partition("#")[0] not in sources:
            _diagnostic_fail("lock.unused_patch", "manifest", "The Git [patch] for `" + patch["name"] + "` matches no request", "Remove the patch or change its version, then run `struo lock`.")
    checksums = {_cargo_solver_identity(package): package.get("checksum") for package in args["packages"]}
    for package in args["locked"]:
        identity = _cargo_solver_identity(package)
        if identity in identities and package.get("checksum") and package["checksum"] != checksums.get(identity):
            _diagnostic_fail("lock.checksum", "lock", "The registry checksum of `" + package["name"] + "@" + package["version"] + "` differs from the pinned one", "Find out why the registry serves different contents before you change the pin.")
    notes = []
    if args.get("imported"):
        locked = {_cargo_solver_identity(package): package for package in args["publication_locked"] if package["source"]}
        moved = sorted([identity[0] + " " + identity[1] for identity in identities if not identity[2].startswith("path+") and identity not in locked])
        unused = len([identity for identity in locked if identity not in identities])
        notes.append("Imported " + args["imported"] + (" without moving a version." if not moved else " and had to choose " + ", ".join(moved) + ".") + " Struo no longer reads it.")
        if unused:
            notes.append("Left out " + str(unused) + " of its entries, which no feature or platform of this workspace uses.")
    return {"targets": [_cargo_struo_lock_target(args["ctx"], _cargo_struo_lock_files(selected, answer["packages"], checksums), notes)]}

# The first crate a build would have to choose a version for, or None when the
# pins settle every request.
def _cargo_struo_lock_unpinned(args, answer):
    if answer["status"] == "needs_metadata":
        pinned = args.get("pinned") or {}
        git = {package["source"].partition("#")[0]: True for package in args["locked"]}
        for request in answer["requests"]:
            source = request["source"]
            if (source.partition("#")[0] not in git) if source.startswith("git+") else (_json_encode([source, request["name"]]) not in pinned):
                return request["name"]
        return None
    if answer["status"] != "resolved":
        return answer["diagnostic"]["target"]
    locked = {_cargo_solver_identity(package): True for package in args["locked"]}
    for package in answer["selection"]["packages"]:
        if not package["source"].startswith("path+") and _cargo_solver_identity(package) not in locked:
            return package["name"]
    return None

# Starts selection over with fresh registry observations, once the pins alone
# do not settle it.
def _cargo_struo_lock_solve(args):
    ctx = args["ctx"]
    refresh = args["locking"]["refresh"]
    ctx = dict(ctx, _graph_salt = refresh, attrs = dict(ctx.get("attrs") or {}, metadata_refresh = refresh), attr = dict(ctx.get("attr") or {}, metadata_refresh = refresh))
    return _cargo_graph_round(dict(
        args,
        ctx = ctx,
        lock_mode = "solve",
        ahead = args.get("pinned"),
        pinned = None,
        packages = [package for package in args["packages"] if package["source"].startswith("path+")],
        registry_packages = [],
        registries = {},
        seen = {},
        observed = [],
        pending = [],
        pending_rest = [],
        git_revisions = {},
        git_expressions = {},
        git_emitted = {},
        git_recursive = {},
        round = args["round"] + 1,
    ))
