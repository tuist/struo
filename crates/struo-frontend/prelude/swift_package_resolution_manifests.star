def _swiftpm_resolution_target_reference(dependency):
    product = dependency.get("product")
    if product:
        return (product[1] if len(product) > 1 else None, product[3] if len(product) > 3 else None)
    by_name = dependency.get("byName")
    if by_name:
        return (by_name[0], by_name[1] if len(by_name) > 1 else None)
    return (None, None)

def _swiftpm_resolution_product_targets(info):
    targets = {target["name"]: target for target in info.get("targets") or []}
    products = {product["name"]: product.get("targets") or [] for product in info.get("products") or []}
    required = {name: True for names in products.values() for name in names}
    for _ in range(len(targets) + 1):
        previous = len(required)
        for name in list(required):
            target = targets.get(name) or {}
            for dependency in target.get("dependencies") or []:
                local = dependency.get("target") or dependency.get("byName") or []
                if local and local[0] in targets:
                    required[local[0]] = True
            for usage in target.get("pluginUsages") or []:
                plugin = usage.get("plugin") or []
                if len(plugin) < 2 or plugin[1] != None:
                    continue
                if plugin[0] in targets:
                    required[plugin[0]] = True
                elif products.get(plugin[0]):
                    required[products[plugin[0]][0]] = True
        if len(required) == previous:
            return required
    fail("Swift package product target traversal did not converge")

def _swiftpm_local_package_path(path):
    # A symbolic link or a case-insensitive file system gives one package
    # directory several spellings; requirements on it must agree on one.
    if not path.startswith("/") or not host_path_exists(path):
        return path
    root = workspace_root().rstrip("/")
    resolved = host_path_canonicalize(path).rstrip("/")
    canonical_root = host_path_canonicalize(root).rstrip("/")
    if resolved == canonical_root:
        return root
    if resolved.startswith(canonical_root + "/"):
        return root + resolved[len(canonical_root):]
    return path

def _swiftpm_resolution_manifest_edges(info, root = False, enabled_traits = []):
    entries = {}
    aliases = {}
    for dependency in info.get("dependencies") or []:
        for kind in ["sourceControl", "fileSystem", "registry"]:
            for entry in dependency.get(kind) or []:
                identity = entry["identity"].lower()
                entries[identity] = (kind, entry)
                aliases[(entry.get("nameForTargetDependencyResolutionOnly") or identity).lower()] = identity
    tools = (info.get("toolsVersion") or {}).get("_version") or "6.0.0"
    old_tools = [int(part) for part in tools.split(".")[:2]] < [5, 2]
    keep_unused = root or old_tools
    targets = None if keep_unused else _swiftpm_resolution_product_targets(info)
    references = {}
    for target in info.get("targets") or []:
        if targets != None and target["name"] not in targets:
            continue
        for dependency in target.get("dependencies") or []:
            name, condition = _swiftpm_resolution_target_reference(dependency)
            identity = (name or "").lower() if keep_unused else aliases.get((name or "").lower())
            if identity in entries:
                references.setdefault(identity, []).append(condition)
        if not keep_unused:
            for usage in target.get("pluginUsages") or []:
                plugin = usage.get("plugin") or []
                identity = aliases.get((plugin[1] or "").lower()) if len(plugin) > 1 else None
                if identity:
                    references.setdefault(identity, []).append(None)
    edges = []
    for identity in sorted(entries):
        conditions = references.get(identity) or []
        if keep_unused:
            used = not conditions or any([condition == None or "traits" not in condition or any([trait in enabled_traits for trait in condition["traits"] or []]) for condition in conditions])
        else:
            used = any([not info.get("traits") or not (condition or {}).get("traits") or any([trait in enabled_traits for trait in condition["traits"]]) for condition in conditions])
        if not used:
            continue
        kind, entry = entries[identity]
        requirement = {"unversioned": _swiftpm_local_package_path(entry["path"])} if kind == "fileSystem" else _swiftpm_manifest_requirement(entry)
        if kind == "registry":
            requirement["kind"] = "registry"
        edge = {"identity": identity, "requirement": requirement}
        if "traits" in entry:
            edge["traits"] = entry["traits"]
        edges.append(edge)
    return edges

def _swiftpm_resolution_trait_info(edges):
    return {"dependencies": [{"sourceControl": [
        dict({"identity": edge["identity"]}, **({"traits": edge["traits"]} if "traits" in edge else {}))
    ]} for edge in edges]}

def _swiftpm_resolution_traits(roots, selected):
    packages = [{"identity": identity, "info": candidate.get("manifest") or _swiftpm_resolution_trait_info(candidate.get("dependencies") or [])} for identity, candidate in sorted(selected.items())]
    packages.append({"identity": "\x00root", "info": _swiftpm_resolution_trait_info(roots)})
    traits = _xcode_swift_package_resolved_traits(packages, ["\x00root"])
    traits.pop("\x00root")
    return traits
