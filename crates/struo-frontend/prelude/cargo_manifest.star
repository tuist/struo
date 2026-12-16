def _cargo_manifest_spend(budget, amount):
    if not _cargo_solver_spend(budget, amount):
        fail("Cargo manifest normalization exhausted its work budget")

def _cargo_manifest_path(root, path):
    return path if _is_absolute_path(path) or not root else root.rstrip("/") + "/" + path

def _cargo_manifest_dependency(alias, value, kind, target, root, shared, workspace_root, edition, registries, budget):
    _cargo_manifest_spend(budget, len(alias) + (len(value) if type(value) in ["string", "dict"] else 1))
    member = {"version": value} if type(value) == "string" else value
    inherited = member.get("workspace", False)
    if inherited:
        value = (shared.get("dependencies") or {}).get(alias)
        if value == None:
            fail("workspace.dependencies has no dependency `" + alias + "`")
        _cargo_manifest_spend(budget, len(value))
        base = {"version": value} if type(value) == "string" else value
        if base.get("optional", False):
            fail("workspace dependency `" + alias + "` cannot be optional")
    else:
        base = member
    if "artifact" in base or "artifact" in member:
        _diagnostic_fail("cargo.artifact_dependency", "manifest", "Cargo artifact dependency `" + alias + "` is not supported by graph resolution", "Use ordinary library dependencies, or build this project with native Cargo until artifact dependency units are supported.")
    if edition == "2024" and ("default_features" in base or "default_features" in member):
        fail("`default_features` is unsupported as of the 2024 edition; use `default-features`")
    defaults = base.get("default-features", base.get("default_features", True))
    override = member.get("default-features", member.get("default_features")) if inherited else None
    if override != None and (override or not defaults or edition == "2024"):
        defaults = override
    features = []
    for values in [base.get("features") or [], (member.get("features") or []) if inherited else []]:
        _cargo_manifest_spend(budget, len(values))
        for value in values:
            _cargo_manifest_spend(budget, len(value))
            features.append(value)
    optional = member.get("optional", False)
    if kind == "dev" and optional:
        fail("development dependency `" + alias + "` cannot be optional")
    name = base.get("package", alias)
    req = base.get("version", "*")
    _cargo_manifest_spend(budget, len(name) + len(req))
    source = None
    if "registry" in base and "registry-index" in base:
        fail("dependency `" + alias + "` must specify only one of registry and registry-index")
    registry = base.get("registry-index")
    if registry == None and "registry" in base:
        registry = registries.get(base["registry"])
        if registry == None:
            fail("registry `" + base["registry"] + "` has no configured index")
    _cargo_manifest_spend(budget, len(registry or ""))
    path = None
    if "path" in base:
        if "git" in base:
            fail("dependency `" + alias + "` cannot specify both path and git")
        _cargo_manifest_spend(budget, len(base["path"]) + len(root) + len(workspace_root))
        path = _cargo_manifest_path(workspace_root if inherited else root, base["path"])
    elif "git" in base:
        reference = [(key, base[key]) for key in ["branch", "tag", "rev"] if key in base]
        if len(reference) > 1:
            fail("Git dependency `" + alias + "` must specify at most one branch, tag or rev")
        _cargo_manifest_spend(budget, len(base["git"]) + (len(reference[0][1]) if reference else 0))
        source = "git+" + base["git"] + ("?" + form_urlencode(reference) if reference else "")
    else:
        source = (registry if registry.startswith("sparse+") else "registry+" + registry) if registry else _CARGO_CRATES_IO_SOURCES[0]
    return {
        "name": name,
        "rename": alias if "package" in base else None,
        "req": req,
        # Cargo matches a dependency without a version to any version of its
        # package, prereleases included, unlike an explicit `*`.
        "any_version": "version" not in base,
        "kind": kind,
        "target": target,
        "source": source,
        "path": path,
        "registry": registry,
        "optional": optional,
        "uses_default_features": defaults,
        "features": sorted(_unique(features)),
    }

def _cargo_manifest_feature_definitions(raw, optional, budget, cache):
    if cache == None:
        return _cargo_feature_definitions(raw, optional, budget)
    features = {}
    hidden = {}
    for name, values in raw.items():
        key = (name, tuple(values))
        _cargo_manifest_spend(budget, 1)
        if key not in cache["definitions"]:
            normalized = _cargo_feature_definitions({name: values}, {}, budget)
            if normalized == None:
                return None
            cache["definitions"][key] = normalized[name]
        features[name] = list(cache["definitions"][key])
        for value in values:
            _cargo_manifest_spend(budget, 1)
            if value.startswith("dep:") and "/" not in value:
                hidden[value.removeprefix("dep:")] = True
    implicit = {alias: True for alias in optional if alias not in hidden and alias not in features}
    generated = _cargo_feature_definitions({}, implicit, budget)
    if generated == None:
        return None
    features.update(generated)
    return features

def _cargo_manifest_features(document, dependencies, budget, allow_invalid = False, cache = None):
    aliases = {}
    optional = {}
    for dependency in dependencies:
        alias = dependency["name"] if dependency.get("rename") == None else dependency["rename"]
        _cargo_manifest_spend(budget, len(alias))
        aliases[alias] = True
        if dependency["optional"]:
            optional[alias] = True
    features = _cargo_manifest_feature_definitions(document.get("features") or {}, optional, budget, cache)
    if features == None:
        fail("Cargo manifest normalization exhausted its work budget")
    used = {}
    for name, values in features.items():
        _cargo_manifest_spend(budget, len(name) if cache == None else 1)
        if not name:
            return _cargo_parse_error("invalid Cargo feature name `" + name + "`", allow_invalid)
        if cache == None or name not in cache["names"]:
            for index, character in enumerate(name.elems()):
                if index == 0:
                    valid = unicode_is_xid(character, position = "start") or character in "_0123456789"
                else:
                    valid = unicode_is_xid(character, position = "continue") or character in "-+."
                if not valid:
                    return _cargo_parse_error("invalid Cargo feature name `" + name + "`", allow_invalid)
            if cache != None:
                cache["names"][name] = True
        for value in values:
            _cargo_manifest_spend(budget, len(value) if cache == None else 1)
            if value.startswith("dep:"):
                alias = value.removeprefix("dep:")
                if "/" in alias or alias not in optional:
                    return _cargo_parse_error("feature `" + name + "` must reference an optional dependency: `" + value + "`", allow_invalid)
                used[alias] = True
            elif "/" in value:
                alias, _, feature = value.partition("/")
                weak = alias.endswith("?")
                alias = alias.removesuffix("?") if weak else alias
                if alias not in aliases or "/" in feature or (weak and alias not in optional):
                    return _cargo_parse_error("feature `" + name + "` has an invalid dependency feature: `" + value + "`", allow_invalid)
                used[alias] = True
            elif value not in features:
                return _cargo_parse_error("feature `" + name + "` references an undefined feature: `" + value + "`", allow_invalid)
    for alias in optional:
        if alias not in used:
            return _cargo_parse_error("optional dependency `" + alias + "` is not included in any feature", allow_invalid)
    return features

_CARGO_DEFAULT_READMES = ["README.md", "README.txt", "README"]

def _cargo_manifest_readme(value, files):
    if value == True:
        return "README.md"
    if value == False:
        return None
    if value != None:
        return value
    for name in _CARGO_DEFAULT_READMES:
        if name in files:
            return name
    return None

def _cargo_manifest_metadata_path(path, windows):
    prefix = ""
    if windows:
        path = path.replace("\\", "/")
        if path.startswith("//./"):
            fail("Cargo inherited metadata does not support Windows device paths")
        verbatim = "//?/" if path.startswith("//?/") else ""
        if verbatim:
            path = path[len(verbatim):]
        if path.startswith("//") or (verbatim and path.startswith("UNC/")):
            unc = "UNC/" if verbatim else "//"
            segments = path[len(unc):].split("/")
            if len(segments) < 2 or not segments[0] or not segments[1] or segments[0] in [".", ".."] or segments[1] in [".", ".."]:
                fail("Cargo inherited metadata requires a Windows UNC server and share")
            return (verbatim + unc + "/".join(segments[:2]), True, segments[2:])
        if len(path) >= 2 and path[1] == ":" and path[0] in "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ":
            if not path[2:].startswith("/"):
                fail("Cargo inherited metadata does not support Windows drive-relative paths; use an absolute or workspace-relative path")
            prefix = verbatim + path[:2]
            path = path[2:]
        elif verbatim:
            fail("Cargo inherited metadata requires a Windows verbatim drive or UNC path")
    return (prefix, path.startswith("/"), path.split("/"))

def _cargo_manifest_metadata_prefix_key(prefix):
    if prefix.endswith(":") and (len(prefix) == 2 or (len(prefix) == 6 and prefix.startswith("//?/"))):
        return prefix[:-2] + prefix[-2:].upper()
    return prefix

def _cargo_manifest_normalize_metadata_parts(segments, rooted):
    parts = []
    for part in segments:
        if part == "" or part == ".":
            continue
        if part == ".." and parts and parts[-1] != "..":
            parts.pop()
        elif part != ".." or not rooted:
            parts.append(part)
    return parts

def _cargo_manifest_inherited_path(root, workspace_root, path, windows = False):
    member_prefix, member_rooted, member_segments = _cargo_manifest_metadata_path(root, windows)
    workspace_prefix, workspace_rooted, workspace_segments = _cargo_manifest_metadata_path(workspace_root, windows)
    prefix, rooted, segments = _cargo_manifest_metadata_path(path, windows)
    if not prefix:
        prefix = workspace_prefix
    if not rooted:
        rooted = workspace_rooted
        segments = workspace_segments + segments
    member = _cargo_manifest_normalize_metadata_parts(member_segments, member_rooted)
    target = _cargo_manifest_normalize_metadata_parts(segments, rooted)
    sep = "\\" if windows else "/"
    if member_rooted != rooted or _cargo_manifest_metadata_prefix_key(member_prefix) != _cargo_manifest_metadata_prefix_key(prefix):
        return prefix.replace("/", sep) + (sep if rooted else "") + sep.join(target)
    shared = 0
    for i in range(min(len(member), len(target))):
        if member[i] != target[i]:
            break
        shared += 1
    return sep.join([".."] * (len(member) - shared) + target[shared:])

# Normalization work grows linearly with the manifest, so the default budget
# does too: crates such as objc2-app-kit declare hundreds of features in 69 KB
# of TOML.
def _cargo_manifest_package(document, root, workspace = {}, workspace_root = "", registries = {}, max_work = None, files = [], workspace_files = []):
    budget = [100000 + 8 * len(repr(document)) if max_work == None else max_work]
    _cargo_manifest_spend(budget, len(root) + len(workspace_root))
    shared = workspace.get("workspace") or {}
    raw = document.get("package") or {}
    _cargo_manifest_spend(budget, len(raw))
    package = {}
    for key, value in raw.items():
        _cargo_manifest_spend(budget, len(key))
        if type(value) == "dict" and value.get("workspace", False):
            value = (shared.get("package") or {}).get(key)
            if key == "readme":
                value = _cargo_manifest_readme(value, workspace_files)
            if value == None:
                fail("workspace.package has no inherited field `" + key + "`")
            if key in ["license-file", "readme"] and type(value) == "string":
                value = _cargo_manifest_inherited_path(root, workspace_root, value, windows = host_os() == "windows")
        if type(value) == "string":
            _cargo_manifest_spend(budget, len(value))
        package[key] = value
    edition = package.get("edition", "2015")
    dependencies = []
    tables = [(None, document)]
    targets = document.get("target") or {}
    _cargo_manifest_spend(budget, len(targets))
    for target in sorted(targets):
        _cargo_manifest_spend(budget, len(target))
        tables.append((target, targets[target]))
    for target, table in tables:
        for key, kind in [("dependencies", None), ("build-dependencies", "build"), ("dev-dependencies", "dev")]:
            legacy = key.replace("-", "_")
            if edition == "2024" and legacy != key and legacy in table:
                fail("`" + legacy + "` is unsupported as of the 2024 edition; use `" + key + "`")
            entries = table.get(key, table.get(legacy)) or {}
            _cargo_manifest_spend(budget, len(entries))
            for alias in sorted(entries):
                dependencies.append(_cargo_manifest_dependency(alias, entries[alias], kind, target, root, shared, workspace_root, edition, registries, budget))
    features = _cargo_manifest_features(document, dependencies, budget)
    return dict(package, version = package.get("version", "0.0.0"), edition = edition, rust_version = package.get("rust-version"), readme = _cargo_manifest_readme(package.get("readme"), files), license_file = package.get("license-file"), dependencies = dependencies, features = features, source = None, manifest_path = _cargo_manifest_path(root, "Cargo.toml"))
