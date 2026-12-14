def _cargo_registry_source(index, allow_invalid = False):
    decoded = url_normalize(index.removeprefix("registry+"), capture_errors = True)
    if decoded["error"] != None:
        return _cargo_parse_error("invalid Cargo registry URL: " + decoded["error"], allow_invalid)
    location = decoded["value"]
    sparse = location.startswith("sparse+")
    if "://" not in location:
        return _cargo_parse_error("Cargo registry URL must support relative paths", allow_invalid)
    base, fragment_separator, fragment = location.partition("#")
    base, query_separator, query = base.partition("?")
    scheme, _, rest = base.partition("://")
    authority, _, path = rest.partition("/")
    path = path.removesuffix("/")
    if not sparse:
        if authority.split("@")[-1].split(":")[0] == "github.com":
            scheme = "https"
            path = path.lower()
        path = path.removesuffix(".git")
    base = scheme + "://" + authority + ("/" + path if path else "") + ("/" if sparse else "")
    location = url_normalize(base + ("?" + query if query_separator else "") + ("#" + fragment if fragment_separator else ""))
    source = ("" if sparse else "registry+") + location
    return _CARGO_CRATES_IO_SOURCES[0] if source in _CARGO_CRATES_IO_SOURCES else source

def _cargo_registry_fields(record, fields, nullable = [], duplicates = {}):
    if type(record) != "dict":
        return False
    for field, expected in fields.items():
        if field in duplicates:
            return False
        if field not in record or (field in nullable and record[field] == None):
            continue
        if type(record[field]) != expected:
            return False
    return True

def _cargo_registry_pubtime(value):
    if value == None:
        return True
    if type(value) != "string" or len(value) != 20:
        return False
    sign = -1 if value.startswith("-") else 1
    if value.startswith("-") or value.startswith("+"):
        value = value[1:]
    parts = []
    for width, separator in [(4, "-"), (2, "-"), (2, "T"), (2, ":"), (2, ":"), (2, "Z")]:
        value = value.lstrip(" \t\n\r\x0c")
        digits = ""
        for index in range(min(width, len(value))):
            if value[index] not in _CARGO_VERSION_DIGITS:
                break
            digits += value[index]
        if not digits or value[len(digits):len(digits) + 1] != separator:
            return False
        parts.append(int(digits))
        value = value[len(digits) + 1:]
    if value:
        return False
    parts[0] *= sign
    year, month, day, hour, minute, second = parts
    if month < 1 or month > 12 or hour > 23 or minute > 59 or second > 60:
        return False
    leap = year % 4 == 0 and (year % 100 != 0 or year % 400 == 0)
    days = [31, 29 if leap else 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31]
    parts[5] = min(second, 59)
    # Jiff reserves room for every supported timezone offset, even for UTC.
    return day >= 1 and day <= days[month - 1] and [-9999, 1, 2, 1, 59, 59] <= parts and parts <= [9999, 12, 30, 22, 0, 0]

def _cargo_registry_entry(entry, source, name, budget, duplicates, feature_cache, platform_cache):
    fields = {"name": "string", "vers": "string", "deps": "list", "cksum": "string", "features": "dict", "features2": "dict", "v": "int", "yanked": "bool", "links": "string", "rust_version": "string", "pubtime": "string"}
    if not _cargo_registry_fields(entry, fields, nullable = ["features2", "v", "yanked", "links", "rust_version", "pubtime"], duplicates = duplicates.get((), {})) or not all([field in entry for field in ["name", "vers", "deps", "cksum"]]):
        return None
    if not _cargo_registry_pubtime(entry.get("pubtime")):
        return None
    schema = entry.get("v")
    schema = 1 if schema == None else schema
    if schema < 0 or schema > 2 or entry["name"] != name:
        return None
    version = entry["vers"]
    _cargo_manifest_spend(budget, len(version) + len(entry.get("rust_version") or ""))
    if _cargo_version_parse(version, allow_invalid = True) == None:
        return None
    rust_version = entry.get("rust_version")
    if rust_version != None and _cargo_rust_version(rust_version, allow_invalid = True) == None:
        return None
    checksum = entry["cksum"]
    if not _cargo_lock_is_hex(checksum, [64]):
        return None
    dependencies = []
    fields = {"name": "string", "req": "string", "package": "string", "registry": "string", "target": "string", "kind": "string", "features": "list", "optional": "bool", "default_features": "bool", "public": "bool", "lib": "bool", "bindep_target": "string", "artifact": "list"}
    for index, dependency in enumerate(entry["deps"]):
        _cargo_manifest_spend(budget, 1)
        if not _cargo_registry_fields(dependency, fields, nullable = ["package", "registry", "target", "kind", "public", "bindep_target", "artifact"], duplicates = duplicates.get(("deps", index), {})) or not all([field in dependency for field in ["name", "req"]]):
            return None
        _cargo_manifest_spend(budget, len(dependency["req"]) + len(dependency.get("registry") or ""))
        if dependency.get("artifact") != None or _cargo_version_requirement(dependency["req"], allow_invalid = True) == None:
            return None
        target = dependency.get("target")
        if target not in platform_cache:
            platform_cache[target] = _cargo_platform_matches(target, {"triple": "", "cfg": {}}, budget, allow_invalid = True) != None
            _cargo_manifest_spend(budget, 0)
        if not platform_cache[target]:
            return None
        alias = dependency["name"]
        package = dependency.get("package")
        registry = dependency.get("registry")
        dependency_source = _cargo_registry_source(registry, allow_invalid = True) if registry != None else source
        if dependency_source == None:
            return None
        kind = dependency.get("kind")
        optional = dependency.get("optional", False)
        if kind == "dev" and optional:
            return None
        features = dependency.get("features", [])
        _cargo_manifest_spend(budget, len(features))
        if any([type(feature) != "string" for feature in features]):
            return None
        dependencies.append({
            "name": package if package != None else alias,
            "rename": alias if package != None else None,
            "source": dependency_source,
            "req": dependency["req"],
            "kind": kind if kind in ["dev", "build"] else None,
            "target": target,
            "registry": registry,
            "path": None,
            "optional": optional,
            "uses_default_features": dependency.get("default_features", True),
            "features": [feature for feature in features if feature],
        })
    features = {}
    for field in ["features", "features2"]:
        definitions = entry.get(field) or {}
        for feature, values in definitions.items():
            if type(values) != "list" or any([type(value) != "string" for value in values]):
                return None
            features.setdefault(feature, []).extend(values)
    features = _cargo_manifest_features({"features": features}, dependencies, budget, allow_invalid = True, cache = feature_cache)
    if features == None:
        return None
    return {
        "name": name,
        "version": version,
        "source": source,
        "dependencies": dependencies,
        "features": features,
        "checksum": checksum,
        "yanked": False if entry.get("yanked") == None else entry["yanked"],
        "links": entry.get("links"),
        "rust_version": rust_version,
    }

def _cargo_registry_unpack(package):
    if "_registry_payload" not in package:
        return package
    metadata = dict(package)
    dependencies, features = json_decode(metadata.pop("_registry_payload"))
    dependencies = [{"name": name, "rename": rename, "source": source or package["source"], "req": req, "kind": kind, "target": target, "registry": registry, "path": None, "optional": optional, "uses_default_features": defaults, "features": requested} for name, rename, source, req, kind, target, registry, optional, defaults, requested in dependencies]
    return dict(metadata, dependencies = dependencies, features = features)

def _cargo_registry_candidates(packages):
    candidates = []
    for package in packages:
        header, _, payload = package.partition("\n")
        name, version, source, checksum, yanked, links, rust_version = json_decode(header)
        candidates.append({"name": name, "version": version, "source": source, "checksum": checksum, "yanked": yanked, "links": links, "rust_version": rust_version, "_registry_payload": payload})
    return candidates

# `versions` limits the result to those versions of the package. A row that
# does not spell one of them is skipped before it is decoded, so reading the
# few versions a lockfile pins does not cost a pass over every release.
def _cargo_registry_packages(text, source, name, max_work = 100000, compact = False, versions = None, text_key = None):
    budget = [max_work]
    # Compact graph observations already have a byte limit on the input file.
    # Keep scanning that bounded file separate from normalizing its entries.
    _cargo_manifest_spend(budget, len(source) + len(name) + (0 if compact else len(text if text_key == None else text[text_key])))
    source = _cargo_registry_source(source)
    packages = []
    found = {}
    wanted = {version: True for version in versions} if versions != None else None
    spellings = [_json_encode(version) for version in versions] if versions != None else None
    # Reuse syntax work, never dependency validity.
    feature_cache = {"definitions": {}, "names": {}}
    platform_cache = {}
    if compact:
        row_limit = min(budget[0], 65536)
        selected = select_lines(text, key = text_key, needles = spellings, max_lines = row_limit, max_line_chars = max_work)
        if selected["exceeded_lines"]:
            fail("Cargo registry index exceeds its line limit")
        _cargo_manifest_spend(budget, selected["total_lines"])
        if selected["exceeded_line_chars"]:
            fail("Cargo registry index row exceeds its size limit")
        lines = selected["lines"]
    else:
        lines = select_lines(text, key = text_key, needles = spellings)["lines"]
    for line in lines:
        decoded = json_decode(line, capture_errors = True, report_duplicates = True)
        if decoded["error"] != None:
            continue
        duplicates = {}
        invalid = False
        for duplicate in decoded["duplicates"]:
            _cargo_manifest_spend(budget, len(duplicate["key"]) + 1)
            for component in duplicate["path"]:
                _cargo_manifest_spend(budget, len(component) if type(component) == "string" else 1)
            if duplicate["path"] in [["features"], ["features2"]]:
                previous = duplicate["previous"]
                _cargo_manifest_spend(budget, len(previous) if type(previous) == "list" else 1)
                if type(previous) != "list" or any([type(value) != "string" for value in previous]):
                    invalid = True
                    break
            duplicates.setdefault(tuple(duplicate["path"]), {})[duplicate["key"]] = True
        if invalid:
            continue
        package = _cargo_registry_entry(decoded["value"], source, name, budget, duplicates, feature_cache, platform_cache)
        _cargo_manifest_spend(budget, 0)
        if package == None:
            continue
        version = package["version"]
        if wanted != None and version not in wanted:
            continue
        if version in found:
            fail("Cargo registry index repeats version `" + version + "` for `" + name + "`")
        found[version] = True
        packages.append(package)
    packages = sorted(packages, key = lambda package: _cargo_version_key(_cargo_version_parse(package["version"])))
    if compact:
        # Keep the complete validated index, but materialize dependencies and features only when a version is tried.
        candidates = []
        remaining = 16 * 1024 * 1024
        if len(packages) * (len(source) + len(name)) > remaining:
            fail("Cargo registry index exceeds its compact metadata limit")
        for p in packages:
            dependencies = [[d["name"], d["rename"], None if d["source"] == source else d["source"], d["req"], d["kind"], d["target"], d["registry"], d["optional"], d["uses_default_features"], d["features"]] for d in p["dependencies"]]
            candidate = _json_encode([p["name"], p["version"], p["source"], p["checksum"], p["yanked"], p["links"], p["rust_version"]]) + "\n" + _json_encode([dependencies, p["features"]])
            remaining -= len(candidate)
            if remaining < 0:
                fail("Cargo registry index exceeds its compact metadata limit")
            candidates.append(candidate)
        return candidates
    return packages
