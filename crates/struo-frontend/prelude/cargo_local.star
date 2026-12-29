_CARGO_CONFIG_PATHS = [".cargo/config", ".cargo/config.toml"]

def _cargo_local_host_path(path):
    if host_os() != "windows":
        return path
    prefix, rooted, segments = _cargo_manifest_metadata_path(path, True)
    parts = _cargo_manifest_normalize_metadata_parts(segments, rooted)
    return (prefix + ("/" if rooted else "") + "/".join(parts)).replace("/", "\\")

def _cargo_local_canonical_path(path):
    path = host_path_canonicalize(_cargo_local_host_path(path))
    return path.replace("\\", "/") if host_os() == "windows" else path

def _cargo_local_document(ctx, path, documents = None):
    relative = _cargo_owner_relative_path(ctx, path)
    original = (ctx.get("files") or {}).get(relative)
    text = original if original != None else host_file_read(_cargo_local_host_path(path))
    if documents != None:
        if path in documents and documents[path] != text:
            fail("Cargo manifest changed during discovery: `" + path + "`")
        documents[path] = text
    return toml_decode(text)

def _cargo_local_layout_files(root):
    files = []
    for path in ["src/lib.rs", "src/main.rs", "build.rs"] + _CARGO_DEFAULT_READMES:
        if host_file_exists(_cargo_local_host_path(root + "/" + path)):
            files.append(path)
    for directory in ["src/bin", "tests", "examples", "benches"]:
        base = root + "/" + directory
        for name in host_read_dir(_cargo_local_host_path(base)):
            path = directory + "/" + name
            if name.endswith(".rs") and host_file_exists(_cargo_local_host_path(root + "/" + path)):
                files.append(path)
            elif host_file_exists(_cargo_local_host_path(root + "/" + path + "/main.rs")):
                files.append(path + "/main.rs")
    return files

def _cargo_local_member_pattern(root, member):
    parts = []
    literal = not any([character in member for character in ["*", "?", "["]])
    for part in _cargo_manifest_path(root, member + "/Cargo.toml").split("/"):
        if part in ["", "."]:
            continue
        if literal and part == ".." and parts and parts[-1] != "..":
            parts.pop()
        else:
            parts.append(part)
    return "/".join(parts)

def _cargo_local_workspace(ctx, path, document, documents):
    if "workspace" in document:
        return path, document
    explicit = (document.get("package") or {}).get("workspace")
    if explicit != None:
        owner = _cargo_local_canonical_path(_cargo_manifest_path(path, explicit))
        workspace = _cargo_local_document(ctx, owner + "/Cargo.toml", documents)
        if "workspace" not in workspace:
            fail("Cargo package.workspace does not name a workspace: `" + owner + "`")
        return owner, workspace
    parent = path
    prefix = _cargo_manifest_metadata_path(path, True)[0] if host_os() == "windows" else ""
    for _ in range(len(path.split("/")) + 1):
        if parent.rstrip("/") == prefix:
            break
        parent = _parent_dir(parent)
        if not parent:
            break
        manifest = parent + "/Cargo.toml"
        if host_file_exists(_cargo_local_host_path(manifest)):
            workspace = _cargo_local_document(ctx, manifest, documents)
            if "workspace" in workspace:
                excluded = (workspace["workspace"] or {}).get("exclude", [])
                if any([_cargo_path_within(_cargo_comparison_path(path), _cargo_comparison_path(_cargo_manifest_path(parent, entry))) for entry in excluded if not any([character in entry for character in ["*", "?", "["]])]):
                    return path, document
                return parent, workspace
    return path, document

def _cargo_local_packages(ctx, manifest, external = False):
    configuration = _cargo_config_document(ctx)
    overrides = [key for key in ["paths", "patch"] if configuration.get(key)]
    if overrides:
        _diagnostic_fail("cargo.config_override", "manifest", "Cargo configuration dependency overrides are not supported by graph resolution: " + ", ".join(overrides), "Remove the overrides, import a provenance-bound metadata_file snapshot, or build this project with native Cargo. Native resolution is never invoked automatically.")
    ctx = dict(ctx, _cargo_path_memo = {})
    manifest = _cargo_local_canonical_path(_workspace_absolute(manifest))
    root = _parent_dir(manifest)
    documents = {}
    document = _cargo_local_document(ctx, manifest, documents)
    root, document = _cargo_local_workspace(ctx, root, document, documents)
    if document.get("replace"):
        return None
    parsed_patches = _cargo_local_patches(document.get("patch") or {}, root, configuration)
    if parsed_patches == None:
        return None
    patches, git_patches = parsed_patches
    if git_patches and not external:
        return None
    workspace = document.get("workspace") or {}
    owner_root = _cargo_owner_relative_path(ctx, root)
    workspace_relative = owner_root == None
    if workspace_relative:
        owner_root = _cargo_workspace_relative_path(ctx, root)
        if owner_root == None:
            fail("Cargo workspace manifest is outside the Struo workspace")
    for field in ["members", "default-members"]:
        for member in workspace.get(field, []):
            if not any([character in member for character in ["*", "?", "["]]) and not host_file_exists(_cargo_local_host_path(_cargo_manifest_path(root, member + "/Cargo.toml"))):
                _diagnostic_fail("cargo.workspace_member", "manifest", "Cargo " + field + " manifest is missing for `" + member + "`", "Point " + field + " at existing workspace packages.")
    members = {}
    if document.get("package") != None:
        members[root] = True
    patterns = [_cargo_local_member_pattern(owner_root, member) for member in workspace.get("members", [])]
    excludes = [_cargo_layout_path_key(owner_root, member + "/Cargo.toml") for member in workspace.get("exclude", [])]
    excluded = {_parent_dir(_cargo_local_canonical_path(_workspace_absolute(path))): True for path in glob(excludes, workspace_relative = workspace_relative)}
    for member in workspace.get("exclude", []):
        if not any([character in member for character in ["*", "?", "["]]):
            directory = ("//" if root.startswith("//") else ("/" if root.startswith("/") else "")) + _cargo_layout_path_key(root, member)
            excluded[directory.rstrip("/")] = True
    for path in glob(patterns, exclude = excludes, workspace_relative = workspace_relative):
        members[_parent_dir(_cargo_local_canonical_path(_workspace_absolute(path)))] = True
    pending = sorted(members) + sorted(patches)
    seen = {}
    packages = []
    for _ in range(10000):
        if not pending:
            defaults = sorted(members) if document.get("package") == None else [root]
            if "default-members" in workspace:
                default_patterns = [_cargo_local_member_pattern(owner_root, member) for member in workspace["default-members"]]
                defaults = [_parent_dir(_cargo_local_canonical_path(_workspace_absolute(path))) for path in glob(default_patterns, workspace_relative = workspace_relative)]
                if any([path not in members for path in defaults]):
                    fail("Cargo default-members must name workspace members")
            package = ctx["label"]["package"]
            prefix = "../" * len(package.split("/")) if package else ""
            inputs = []
            for path in sorted(documents):
                relative = _cargo_workspace_relative_root(ctx, path)
                if not _is_absolute_path(relative):
                    inputs.append(prefix + relative)
            return {"packages": packages, "root": root, "document": document, "default_members": defaults, "documents": documents, "manifest_inputs": inputs, "git_patches": git_patches}
        path = pending.pop()
        if path in seen:
            continue
        seen[path] = True
        doc = _cargo_local_document(ctx, path + "/Cargo.toml", documents)
        # Like Cargo, only the workspace root's `[patch]` applies.
        if doc.get("replace"):
            return None
        registries = {name: value["index"] for name, value in (_cargo_config_document(ctx).get("registries") or {}).items() if value.get("index")}
        package_root, package_workspace = _cargo_local_workspace(ctx, path, doc, documents)
        files = _cargo_local_layout_files(path)
        inherited_readme = type(doc["package"].get("readme")) == "dict"
        workspace_files = [name for name in _CARGO_DEFAULT_READMES if host_file_exists(_cargo_local_host_path(package_root + "/" + name))] if inherited_readme else []
        package = _cargo_manifest_package(doc, path, workspace = package_workspace, workspace_root = package_root, registries = registries, files = files, workspace_files = workspace_files)
        targets = _cargo_manifest_targets(package, doc, files)
        dependencies = []
        for dependency in package["dependencies"]:
            if dependency.get("kind") == "dev" and path not in members:
                dependencies.append(dependency)
                continue
            if dependency.get("path") == None:
                if not external:
                    return None
                dependencies.append(dict(dependency, source = dependency["source"] if dependency["source"].startswith("git+") else _cargo_registry_source(dependency["source"])))
                continue
            source = _cargo_local_canonical_path(dependency["path"])
            if "workspace" in document and source.startswith(root + "/") and not any([_cargo_path_within(source, directory) for directory in excluded]):
                members[source] = True
            dependencies.append(dict(dependency, source = "path+" + source))
            pending.append(source)
        patched = patches.get(path) or {}
        for name in patched:
            if name != package["name"]:
                _diagnostic_fail("cargo.patch", "manifest", "Cargo patch `" + name + "` points at package `" + package["name"] + "`", "Name the patch after the package at its path, or set `package = \"" + package["name"] + "\"`.")
        packages.append(dict(package, source = "path+" + path, workspace_member = path in members, dependencies = dependencies, targets = targets, proc_macro = any(["proc-macro" in target["kind"] for target in targets]), patch_sources = sorted(_unique([source for sources in patched.values() for source in sources]))))
    fail("Cargo local manifest discovery exceeded 10000 packages")

# The root manifest's `[patch.<source>]` path and git entries.
# Path entries are keyed by canonical package directory, then package name,
# then the patched source keys. Git entries are listed with their target
# package name, patched source key, and git source string.
def _cargo_local_patches(table, root, configuration):
    registries = configuration.get("registries") or {}
    patches = {}
    git_patches = []
    for key, entries in table.items():
        if key == "crates-io":
            source = _CARGO_CRATES_IO_SOURCES[0]
        elif (registries.get(key) or {}).get("index"):
            source = _cargo_registry_source(registries[key]["index"])
        elif "://" in key:
            source = "git-patch+" + _cargo_git_canonical_url(key)
        else:
            return None
        for alias, spec in entries.items():
            if type(spec) != "dict":
                return None
            has_path = spec.get("path") != None
            has_git = "git" in spec
            if has_path == has_git:
                return None
            pkg_name = spec.get("package", alias)
            if has_path:
                path = _cargo_local_canonical_path(_cargo_manifest_path(root, spec["path"]))
                patches.setdefault(path, {}).setdefault(pkg_name, []).append(source)
            else:
                reference = [(field, spec[field]) for field in ["branch", "tag", "rev"] if field in spec]
                if len(reference) > 1:
                    return None
                git_source = "git+" + spec["git"] + ("?" + form_urlencode(reference) if reference else "")
                git_patches.append({"name": pkg_name, "patched_source": source, "source": git_source})
    return (patches, git_patches)

def _cargo_local_platform(rustc, triple):
    cfg = {}
    for line in host_cached_command([rustc, "--print", "cfg", "--target", triple], inputs = []).split("\n"):
        key, equals, value = line.partition("=")
        if key:
            cfg.setdefault(key, [])
            if equals:
                cfg[key].append(json_decode(value))
    return {"triple": triple, "cfg": cfg}

def _cargo_local_nodes(packages, units, ids, context):
    nodes = []
    libraries = {_cargo_solver_identity(package): _cargo_library_target(package) for package in packages}
    for package in packages:
        identity = _cargo_solver_identity(package)
        unit = units.get((identity, context)) or units.get((identity, "host" if context == "target" else "target"))
        if unit == None:
            continue
        edges = {}
        for edge in unit["dependencies"]:
            dependency = package["dependencies"][edge["slot"]]
            child = ids[tuple(edge["package"])]
            library = libraries[tuple(edge["package"])]
            name = (dependency.get("rename") or (library["name"] if library != None else dependency["name"])).replace("-", "_")
            edges.setdefault((name, child), []).append({"kind": dependency.get("cargo_kind"), "target": dependency.get("cargo_target")})
        nodes.append({"id": ids[identity], "features": unit["features"], "_graph_host_only": context == "target" and (identity, "target") not in units, "deps": [{"name": name, "pkg": child, "dep_kinds": kinds} for (name, child), kinds in sorted(edges.items())]})
    return nodes

def _cargo_local_roots(ctx, local):
    packages = local["packages"]
    roots = []
    requested = _rust_attr(ctx, "features", [])
    consumed = {}
    for package in packages:
        if not package["workspace_member"]:
            continue
        features = []
        aliases = {dependency.get("rename") or dependency["name"]: True for dependency in package["dependencies"]}
        for feature in requested:
            owner, slash, name = feature.partition("/")
            if slash and owner == package["name"]:
                features.append(name)
                consumed[feature] = True
            if slash and owner in aliases:
                features.append(feature)
                consumed[feature] = True
            elif not slash and feature in package["features"]:
                features.append(feature)
                consumed[feature] = True
        if _rust_attr(ctx, "all_features", False):
            features = sorted(_unique(features + sorted(package["features"])))
        roots.append({"name": package["name"], "source": package["source"], "features": features, "default_features": not _rust_attr(ctx, "no_default_features", False)})
    for feature in requested:
        if feature not in consumed:
            _diagnostic_fail("cargo.feature", "features", "Cargo workspace has no requested feature `" + feature + "`", "Select a declared workspace feature or dependency/feature.")
    return roots

def _cargo_member_incoming_roots(packages, roots):
    # A workspace build unifies the features one member's dependency asks of
    # another, so a member's targets that require such a feature are enabled.
    requested = {root["source"]: root for root in roots}
    for package in packages:
        if not package["workspace_member"]:
            continue
        for dependency in package["dependencies"]:
            root = requested.get(dependency.get("source"))
            if root == None or dependency.get("optional", False) or dependency.get("kind") == "dev":
                continue
            features = [feature for feature in dependency.get("features") or [] if feature not in root["features"]]
            defaults = dependency.get("uses_default_features", True) and not root["default_features"]
            if features or defaults:
                requested[root["source"]] = dict(root, features = root["features"] + features, default_features = root["default_features"] or defaults)
    return [requested[root["source"]] for root in roots]

def _cargo_requested_member_roots(ctx, seed_targets, roots):
    requested = ctx.get("requested_targets") or []
    if not requested or len(roots) <= 1:
        return None
    prefix = (ctx["label"]["package"] + "/") if ctx["label"]["package"] else ""
    target_member = {}
    for target in seed_targets:
        member = (target.get("attrs") or {}).get("cargo_package")
        if member:
            target_member[prefix + target["name"]] = member
    selected = {}
    for req in requested:
        member = target_member.get(req)
        if member == None:
            return None
        selected[member] = True
    if len(selected) >= len(roots):
        return None
    scoped = [root for root in roots if root["name"] in selected]
    return scoped if scoped and len(scoped) < len(roots) else None

def _cargo_local_reachable_units(prepared, scoped_roots, resolver, host, target, budget):
    local_by_key = {(pkg["name"], pkg["source"]): _cargo_solver_identity(pkg) for pkg in prepared}
    selection_packages = []
    for pkg in prepared:
        edges = []
        for slot, dep in enumerate(pkg.get("dependencies") or []):
            child = local_by_key.get((dep["name"], dep["source"]))
            if child != None:
                edges.append({"slot": slot, "package": list(child)})
        selection_packages.append({
            "name": pkg["name"],
            "version": pkg["version"],
            "source": pkg["source"],
            "dependency_edges": edges,
        })
    return _cargo_compile_contexts(
        prepared,
        {"packages": selection_packages},
        scoped_roots,
        resolver,
        host,
        target,
        True,
        budget,
        partial = True,
    )

def _cargo_local_unit_signature(prepared, units, active_roots, host, target, budget):
    local_by_key = {(pkg["name"], pkg["source"]): _cargo_solver_identity(pkg) for pkg in prepared}
    prepared_by_id = {_cargo_solver_identity(pkg): pkg for pkg in prepared}
    root_ids = {}
    for root in active_roots:
        identity = local_by_key.get((root["name"], root["source"]))
        if identity != None:
            root_ids[identity] = True
    unit_features_map = {}
    ext_reqs = []
    definitions = {}
    for unit in units:
        identity = tuple(unit["package"])
        context = unit["context"]
        unit_features = sorted(unit.get("features") or [])
        unit_key = (identity, context)
        unit_features_map[unit_key] = sorted(_unique(unit_features_map.get(unit_key, []) + unit_features))
        package = prepared_by_id.get(identity)
        if package == None:
            continue
        active_slots = {}
        for slot, dependency in enumerate(package.get("dependencies") or []):
            kind = dependency.get("cargo_kind")
            if kind == "dev" and identity not in root_ids:
                continue
            platform = host if context == "host" or kind == "build" else target
            active = _cargo_platform_matches(dependency.get("cargo_target"), platform, budget)
            if active == None:
                return None
            if active and (kind != "dev" or context == "target" or package.get("proc_macro", False)):
                active_slots[slot] = True
        slotted = dict(package, dependencies = [dict(dep, slot = slot) for slot, dep in enumerate(package.get("dependencies") or [])])
        closure = _cargo_feature_closure(slotted, unit_features, default_features = False, budget = budget, active_slots = active_slots, definitions = definitions)
        if closure["status"] != "resolved":
            return None
        for dependency in closure["dependencies"]:
            if dependency["slot"] not in active_slots:
                continue
            if (dependency["name"], dependency["source"]) in local_by_key:
                continue
            domain = "host" if context == "host" or dependency.get("cargo_kind") == "build" else "target"
            ext_reqs.append((
                domain,
                dependency["name"],
                dependency["source"],
                dependency.get("req", "*"),
                dependency.get("default_features", True),
                tuple(sorted(dependency.get("features") or [])),
            ))
    return (
        unit_features_map,
        sorted(_unique(ext_reqs)),
    )

def _cargo_scope_workspace_selection(ctx, local, packages, prepared, ids, roots, seed_targets, resolver, host, target):
    if local["document"].get("patch"):
        return None
    scoped_roots = _cargo_requested_member_roots(ctx, seed_targets, roots)
    if scoped_roots == None:
        return None
    budget = [max(1000000, len(packages) * 16000)]
    units = _cargo_local_reachable_units(prepared, scoped_roots, resolver, host, target, budget)
    if units == None:
        return None
    features_by_id = {}
    for unit in units:
        identity = tuple(unit["package"])
        features_by_id[identity] = sorted(_unique(features_by_id.get(identity, []) + (unit.get("features") or [])))
    member_by_id = {_cargo_solver_identity(pkg): pkg for pkg in packages if pkg.get("workspace_member", False)}
    reachable_ids = {ids[identity]: True for identity in features_by_id if identity in member_by_id}
    reachable_names = {member_by_id[identity]["name"]: True for identity in features_by_id if identity in member_by_id}
    if not reachable_ids:
        return None
    if len(reachable_ids) == len(member_by_id):
        full_units = _cargo_local_reachable_units(prepared, roots, resolver, host, target, budget)
        if full_units != None:
            scoped_sig = _cargo_local_unit_signature(prepared, units, scoped_roots, host, target, budget)
            full_sig = _cargo_local_unit_signature(prepared, full_units, roots, host, target, budget)
            if scoped_sig != None and full_sig != None:
                scoped_units_map, scoped_exts = scoped_sig
                full_units_map, full_exts = full_sig
                if scoped_exts == full_exts and all([full_units_map.get(key) == features for key, features in scoped_units_map.items()]):
                    return None
    nodes = [
        {"id": ids[identity], "deps": [], "features": features_by_id.get(identity, [])}
        for identity in sorted(member_by_id)
        if identity in features_by_id
    ]
    metadata = {
        "packages": [dict(package, id = ids[_cargo_solver_identity(package)], source = None) for package in packages],
        "_struo_workspace_inputs": local["manifest_inputs"],
        "workspace_root": local["root"],
        "workspace_members": [ids[_cargo_solver_identity(package)] for package in packages if package["workspace_member"]],
        "resolve": {"nodes": nodes},
    }
    scoped_seed = _cargo_workspace_emit(ctx, {"metadata": metadata, "specs": [], "split_host": False, "emit_package_ids": reachable_ids})
    prefix = (ctx["label"]["package"] + "/") if ctx["label"]["package"] else ""
    emitted_ids = {prefix + target["name"]: True for target in scoped_seed["targets"]}
    # If any requested target required a feature that only an unselected member
    # enabled, keep full-workspace resolution instead of dropping that target.
    if not all([req in emitted_ids for req in (ctx.get("requested_targets") or [])]):
        return None
    return {
        "roots": scoped_roots,
        "seed": scoped_seed,
        "members": reachable_names,
    }

def _cargo_local_metadata(ctx, manifest, rustc, host_triple):
    local = _cargo_local_packages(ctx, manifest)
    if local == None:
        return None
    packages = local["packages"]
    roots = _cargo_local_roots(ctx, local)
    workspace = local["document"].get("workspace") or {}
    resolver = workspace.get("resolver", local["document"].get("package", {}).get("resolver"))
    if resolver == None:
        root_packages = [package for package in packages if _parent_dir(package["manifest_path"]) == local["root"]]
        edition = root_packages[0]["edition"] if root_packages else "2015"
        resolver = "3" if edition == "2024" else ("2" if edition == "2021" else "1")
    lock_path = _rust_attr(ctx, "lockfile", "Cargo.lock")
    lock_text = (ctx.get("files") or {}).get(lock_path)
    locked = _cargo_lock_packages(toml_decode(lock_text), retain_replacements = True) if lock_text != None else []
    host = _cargo_local_platform(rustc, host_triple)
    target = _rust_target(ctx) or host_triple
    target_platform = host if target == host_triple else _cargo_local_platform(rustc, target)
    ids = {_cargo_solver_identity(package): package["source"] for package in packages}
    if (ctx.get("requested_targets") or []) and len(roots) > 1 and not local["document"].get("patch"):
        prepared = _cargo_selection_packages(packages, [max(1000000, len(packages) * 16000)])
        if prepared != None:
            seed_roots = _cargo_member_incoming_roots(packages, roots)
            seed_nodes = [
                {"id": ids[_cargo_solver_identity(package)], "deps": [], "features": _cargo_feature_closure(package, seed_roots[index]["features"], default_features = seed_roots[index]["default_features"])["features"]}
                for index, package in enumerate([package for package in prepared if package.get("workspace_member", False)])
            ]
            seed_metadata = {
                "packages": [dict(package, id = ids[_cargo_solver_identity(package)], source = None) for package in packages],
                "_struo_workspace_inputs": local["manifest_inputs"],
                "workspace_root": local["root"],
                "workspace_members": [ids[_cargo_solver_identity(package)] for package in packages if package["workspace_member"]],
                "resolve": {"nodes": seed_nodes},
            }
            seed_ctx = dict(ctx, _cargo_rustc = [rustc, host_triple], _cargo_shared_attrs = _cargo_shared_attrs(ctx))
            seed = _cargo_workspace_emit(seed_ctx, {"metadata": seed_metadata, "specs": [], "split_host": False})
            scoped = _cargo_scope_workspace_selection(seed_ctx, local, packages, prepared, ids, roots, seed["targets"], resolver, host, target_platform)
            if scoped != None:
                roots = scoped["roots"]
    configuration = _cargo_config_document(ctx).get("resolver") or {}
    version = _rustc_verbose_version(rustc).split("\n", 1)[0].split(" ")[1]
    answer = _cargo_resolve_manifest_graph(packages, roots, locked = locked, resolver = resolver, host = host, target = target_platform, dev_units = True, incompatible_rust_versions = configuration.get("incompatible-rust-versions"), rustc_version = version, workspace_root = local["root"])
    if answer["status"] != "resolved":
        _diagnostic_fail(answer["diagnostic"]["code"], "manifest", answer["diagnostic"]["message"], "Reconcile dependency requirements and Cargo.lock.")
    units = {(tuple(unit["package"]), unit["context"]): unit for unit in answer["units"]}
    variants = _cargo_host_variants(units, [4000000])
    force_split = _cargo_requires_host_variants(ctx, _rust_target(ctx), host_triple)
    members = [ids[_cargo_solver_identity(package)] for package in packages if package["workspace_member"]]
    active_ids = {ids[_cargo_solver_identity(package)]: True for package in packages if (_cargo_solver_identity(package), "target") in units or (_cargo_solver_identity(package), "host") in units}
    metadata = {
        "packages": [dict(package, id = ids[_cargo_solver_identity(package)], source = None, _graph_share_host = not force_split and _cargo_solver_identity(package) not in variants, _graph_member_host = (force_split or _cargo_solver_identity(package) in variants) and (_cargo_solver_identity(package), "host") in units and not package.get("proc_macro", False)) for package in packages],
        "_struo_workspace_inputs": local["manifest_inputs"],
        "workspace_root": local["root"],
        "workspace_members": members,
        "workspace_default_members": ["path+" + path for path in local["default_members"]],
        "resolve": {"nodes": _cargo_local_nodes(answer["packages"], units, ids, "target")},
    }
    host_metadata = dict(metadata, resolve = {"nodes": _cargo_local_nodes(answer["packages"], units, ids, "host")})
    local = {"metadata": metadata, "host_metadata": host_metadata, "split_host": force_split or bool(variants), "lock": toml_decode(lock_text) if lock_text != None else {}}
    if len(active_ids) < len(packages):
        local["emit_package_ids"] = active_ids
    dev_variants = _cargo_dev_variants(answer["packages"], answer["build_units"], answer["units"])
    if dev_variants:
        built = {(tuple(unit["package"]), unit["context"]): unit for unit in answer["build_units"]}
        built_ids = {ids[_cargo_solver_identity(package)]: True for package in packages if (_cargo_solver_identity(package), "target") in built or (_cargo_solver_identity(package), "host") in built}
        local["build_metadata"] = dict(metadata, resolve = {"nodes": _cargo_local_nodes(answer["packages"], built, ids, "target")})
        local["build_host_metadata"] = dict(metadata, resolve = {"nodes": _cargo_local_nodes(answer["packages"], built, ids, "host")})
        local["dev_variants"] = _cargo_dev_variant_keys(metadata["packages"], {ids[identity]: True for identity in dev_variants}, _rust_target(ctx))
        if len(built_ids) < len(packages):
            local["build_emit_package_ids"] = built_ids
    return local
