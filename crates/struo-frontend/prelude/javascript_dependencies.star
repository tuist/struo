_JS_DEPS_NODE_TOOL = tool("node", executables = ["node"])

_JS_DEFAULT_REGISTRY = "https://registry.npmjs.org/"
_JS_LOCKFILES = [("pnpm-lock.yaml", "pnpm"), ("package-lock.json", "npm"), ("bun.lock", "bun"), ("yarn.lock", "yarn")]
_JS_REPAIRS = {
    "pnpm": "pnpm install --lockfile-only",
    "npm": "npm install --package-lock-only",
    "bun": "bun install --lockfile-only",
    "yarn": "yarn install",
    "berry": "yarn install --mode=update-lockfile",
}
_JS_DEP_FIELDS = ["dependencies", "devDependencies", "optionalDependencies"]
_JS_PACKAGE_DEP_FIELDS = ["dependencies", "optionalDependencies", "peerDependencies"]
_JS_FOREVER = 100000000
_JS_NATIVE_INSTALL_ATTRS = {"allow_network": "bool", "install_args": "list<string>", "package_manager": "string", "package_manager_executable": "string", "package_manager_files": "list<string>", "package_json": "string", "npmrc": "string", "node": "string"}

def _js_join(*parts):
    return "/".join([part for part in parts if part and part != "."])

def _js_dirname(path):
    index = path.rfind("/")
    return path[:index] if index >= 0 else ""

def _js_safe(value):
    return value.replace("/", "+").replace(":", "+").replace("\\", "+")

def _js_package_name_basename(name):
    return name.split("/")[-1]

def _js_tarball_url(registry, name, version):
    if not registry.endswith("/"):
        registry = registry + "/"
    return registry + name + "/-/" + _js_package_name_basename(name) + "-" + version + ".tgz"

def _js_registries(npmrc):
    registries = {"": _JS_DEFAULT_REGISTRY}
    for raw in npmrc.replace("\r", "\n").split("\n"):
        line = raw.strip().strip("\ufeff").strip()
        if not line or line.startswith("#") or line.startswith(";") or "=" not in line:
            continue
        key, value = line.split("=", 1)
        key = key.strip()
        value = value.strip().strip("\"'")
        if key == "registry":
            registries[""] = value
        elif key.startswith("@") and key.endswith(":registry"):
            registries[key[:-len(":registry")]] = value
    return registries

def _js_registry_for(registries, name):
    if name.startswith("@"):
        return registries.get(name.split("/")[0]) or registries[""]
    return registries[""]

def _js_platform_matches(values, host):
    values = values or []
    if type(values) == type(""):
        values = [values]
    positive = [value for value in values if not value.startswith("!")]
    if host and ("!" + host) in values:
        return False
    return not positive or not host or "any" in positive or host in positive

def _js_host_platform():
    os = {"macos": "darwin", "linux": "linux", "windows": "win32"}.get(host_os(), host_os())
    arch = {"x86_64": "x64", "aarch64": "arm64", "arm64": "arm64", "x86": "ia32"}.get(host_arch(), host_arch())
    return (os, arch)

def _js_package_ok(entry, platform):
    if entry.get("libc"):
        if len(platform) == 3:
            return _js_platform_matches(entry.get("os"), platform[0]) and _js_platform_matches(entry.get("cpu"), platform[1]) and _js_platform_matches(entry["libc"], platform[2])
        _diagnostic_fail("javascript.libc", "lockfile", "libc-constrained packages require the native installer until libc selection is modeled.", ["Use the native package manager to install this workspace"])
    return _js_platform_matches(entry.get("os"), platform[0]) and _js_platform_matches(entry.get("cpu"), platform[1])

def _js_declared(manifest, fields = _JS_DEP_FIELDS):
    out = {}
    for field in fields:
        for name, spec in (manifest.get(field) or {}).items():
            out[name] = str(spec)
    return out

def _js_owner_path(ctx, relative):
    return workspace_root() + "/" + _js_join(ctx["label"]["package"], relative)

def _javascript_configuration_contains_credentials(value):
    lowered = value.lower()
    markers = ["_authtoken", "_password", "_auth=", "npmauthtoken", "npmauthident", "token =", "token=", "password =", "password="]
    return any([marker in lowered for marker in markers])

def _javascript_url_contains_credentials(url, proxy = False, active = False):
    if active and url != None and type(url) != "string" and not (proxy and url == False):
        fail("Package manager configuration URL is invalid and cannot be staged.")
    if type(url) != "string" or not url:
        return False
    if proxy and "://" not in url:
        url = "http://" + url
    elif not proxy and url.startswith("//"):
        url = "http:" + url
    parsed = url_normalize(url, capture_errors = True)
    if parsed["error"]:
        if active:
            fail("Package manager configuration URL is invalid and cannot be staged.")
        return False
    remainder = parsed["value"].split(":", 1)[1]
    if not remainder.startswith("//"):
        return False
    authority = remainder[2:]
    for delimiter in "/?#".elems():
        authority = authority.split(delimiter, 1)[0]
    return "@" in authority

def _javascript_validate_configuration(ctx, path, contents):
    credentials = False
    config = {}
    if _basename(path) == ".yarnrc.yml":
        config = yaml_decode(contents) or {}
        auth_keys = ["npmAuthToken", "npmAuthIdent"]
        url_keys = ["httpProxy", "httpsProxy", "npmRegistryServer", "npmPublishRegistry", "npmAuditRegistry"]
        for raw_line in contents.split("\n"):
            line = raw_line.lstrip()
            if line.startswith("#"):
                assignment = line[1:].strip().split(":", 1)
                if len(assignment) == 2:
                    key = assignment[0].strip().strip("\"'")
                    value = assignment[1].strip().strip("\"'")
                    credentials = credentials or (key in auth_keys and bool(value)) or (key in url_keys and _javascript_url_contains_credentials(value))
        settings = [config]
        for section in ["npmRegistries", "npmScopes", "networkSettings"]:
            entries = config.get(section)
            if type(entries) == "dict":
                settings.extend([entry for entry in entries.values() if type(entry) == "dict"])
        for entry in settings:
            credentials = credentials or any([key in entry for key in auth_keys])
            credentials = credentials or any([_javascript_url_contains_credentials(entry.get(key), active = True) for key in url_keys])
    else:
        credentials = _javascript_configuration_contains_credentials(contents)
        values = []
        if _basename(path) == "pnpm-workspace.yaml":
            config_values = yaml_decode(contents)
            if type(config_values) == "dict":
                values.extend(config_values.keys())
                for key, value in config_values.items():
                    if key.replace("-", "").lower() in ["httpproxy", "httpsproxy", "proxy"]:
                        credentials = credentials or _javascript_url_contains_credentials(value, proxy = True, active = True)
                    elif key == "registry" or (key.startswith("@") and key.endswith(":registry")):
                        credentials = credentials or _javascript_url_contains_credentials(value, active = True)
                    else:
                        values.append(value)
            else:
                values.append(config_values)
        elif _basename(path) == ".npmrc":
            for raw in contents.replace("\r", "\n").split("\n"):
                line = raw.strip()
                comment = line.startswith("#") or line.startswith(";")
                line = line.lstrip("#;").strip()
                assignment = line.split("=", 1)
                if len(assignment) == 2:
                    key = assignment[0].strip().strip("\"'") if comment else _js_pnpm_ini_text(assignment[0])
                    value = assignment[1].strip().strip("\"'") if comment else _js_pnpm_ini_text(assignment[1])
                    proxy_key = key.replace("-", "").lower() in ["httpproxy", "httpsproxy", "proxy"]
                    registry_key = key == "registry" or (key.startswith("@") and key.endswith(":registry"))
                    credentials = credentials or _javascript_configuration_contains_credentials(key + "=" + value)
                    credentials = credentials or _javascript_url_contains_credentials(value, proxy = proxy_key, active = not comment and (proxy_key or registry_key))
                    if not proxy_key:
                        values.append(value)
                else:
                    values.append(line)
        if _basename(path) == "pnpm-workspace.yaml":
            values.extend([line.lstrip().lstrip("#").strip() for line in contents.split("\n") if line.lstrip().startswith("#")])
        for index in range(_JS_FOREVER):
            if index >= len(values):
                break
            value = values[index]
            if type(value) == "dict":
                values.extend(value.keys())
                values.extend(value.values())
            elif type(value) == "list":
                values.extend(value)
            elif type(value) == "string":
                credentials = credentials or _javascript_configuration_contains_credentials(value) or _javascript_url_contains_credentials(value)
        if len(values) > _JS_FOREVER:
            fail(ctx["label"]["id"] + ": configuration exceeds the value limit")
    if credentials:
        fail(ctx["label"]["id"] + ": " + path + " must not contain authentication tokens or passwords because dependency inputs may be stored in a shared cache")
    return config

def _js_yarn_launcher(ctx):
    config = yaml_decode((ctx.get("files") or {}).get(".yarnrc.yml") or "{}") or {}
    path = config.get("yarnPath") or ""
    if not path:
        return ""
    if type(path) != "string" or path.startswith("/") or "\\" in path or ":" in path:
        fail(ctx["label"]["id"] + ": yarnPath must be a relative path inside its package")
    if ".." in path.split("/"):
        fail(ctx["label"]["id"] + ": yarnPath cannot contain `..`")
    path = "/".join([part for part in path.split("/") if part and part != "."])
    absolute = _js_owner_path(ctx, path)
    if not path or not host_file_exists(absolute) or host_symlink_target(absolute) or not host_path_is_within(absolute, _js_owner_path(ctx, "")):
        fail(ctx["label"]["id"] + ": yarnPath must be a regular file inside its package, not a symlink")
    if path == "node_modules" or path.startswith("node_modules/"):
        fail(ctx["label"]["id"] + ": yarnPath must not overlap node_modules")
    _js_record_read(ctx, path, host_file_read(absolute))
    return path

def _js_record_read(ctx, relative, text):
    if "_source_reads" in ctx:
        ctx["_source_reads"][_js_join(ctx["label"]["package"], relative)] = {"kind": "absent"} if text == None else {"kind": "sha256", "digest": content_digest(text, "sha256")}

def _js_read_dir(ctx, relative):
    names = host_read_dir(_js_owner_path(ctx, relative))
    if "_source_directories" in ctx:
        path = _js_join(ctx["label"]["package"], relative)
        ctx["_source_directories"][path] = {"path": path, "entries": sorted([name for name in names if name != ".struo"]), "exclude": [".struo"]}
    return names

def _js_read_manifest(ctx, member):
    if member:
        _js_check_path(ctx, member)
    if not member:
        text = (ctx.get("files") or {}).get("package.json")
        if text == None:
            text = host_file_read(_js_owner_path(ctx, "package.json"))
        _js_record_read(ctx, "package.json", text)
        return json_decode(text)
    path = _js_owner_path(ctx, member + "/package.json")
    if not host_file_exists(path):
        _js_record_read(ctx, member + "/package.json", None)
        return None
    text = host_file_read(path)
    _js_record_read(ctx, member + "/package.json", text)
    return json_decode(text)

def _js_child_dirs(ctx, directory):
    return [
        _js_join(directory, name)
        for name in _js_read_dir(ctx, directory)
        if name not in ["node_modules", "bower_components"] and not name.startswith(".") and not host_symlink_target(_js_owner_path(ctx, _js_join(directory, name))) and _js_read_dir(ctx, _js_join(directory, name))
    ]

def _js_workspace_globs(pattern):
    if any([operator + "(" in pattern for operator in ["@", "!", "+", "?", "*"]]):
        _diagnostic_fail("javascript.workspace_pattern", "lockfile", "Extglobs are not supported in workspace pattern `" + pattern + "`.", ["Use separate workspace patterns instead"])
    pending = [pattern.removeprefix("!").rstrip("/").removeprefix("./")]
    result = []
    for index in range(256):
        if index == len(pending):
            return result
        item = pending[index]
        if "{" not in item and "}" not in item:
            result.append(item)
            continue
        before, middle = item.rsplit("{", 1) if "{" in item else (item, "")
        if "}" not in middle:
            break
        alternatives, after = middle.split("}", 1)
        if ".." in alternatives and "," not in alternatives:
            break
        pending.extend([before + part + after for part in alternatives.split(",")])
    _diagnostic_fail("javascript.workspace_pattern", "lockfile", "Unsupported, invalid or excessive brace alternatives in workspace pattern `" + pattern + "`.", ["Use separate workspace patterns instead"])

def _js_expand_member_globs(ctx, patterns):
    """Workspace member directories matched by `workspaces`-style patterns."""
    excluded = []
    included = []
    for pattern in patterns:
        (excluded if pattern.startswith("!") else included).extend(_js_workspace_globs(pattern))
    out = []
    for pattern in included:
        if not pattern or pattern == ".":
            continue
        _js_check_path(ctx, pattern)
        candidates = [""]
        for segment in pattern.split("/"):
            next = []
            for candidate in candidates:
                if segment == "**":
                    found = [candidate]
                    for index in range(_JS_FOREVER):
                        if index >= len(found) or len(found) > 10000:
                            break
                        found.extend(_js_child_dirs(ctx, found[index]))
                    next.extend(found)
                elif any([char in segment for char in ["*", "?", "["]]):
                    next.extend([child for child in _js_child_dirs(ctx, candidate) if glob_matches(segment, _basename(child))])
                else:
                    next.append(_js_join(candidate, segment))
            candidates = next
        for candidate in candidates:
            if candidate and candidate not in out and not any([glob_matches(pattern + "/package.json", candidate + "/package.json") for pattern in excluded]):
                path = candidate + "/package.json"
                if host_file_exists(_js_owner_path(ctx, path)):
                    out.append(candidate)
                else:
                    _js_record_read(ctx, path, None)
    return sorted(out)

def _js_workspace_patterns(ctx, manifest, manager):
    if manager == "pnpm":
        text = (ctx.get("files") or {}).get("pnpm-workspace.yaml")
        if text == None:
            return []
        packages = (yaml_decode(text) or {}).get("packages")
        if packages != None:
            return packages
        major = (manifest.get("packageManager") or "").removeprefix("pnpm@").split(".")[0]
        return ["**"] if major.isdigit() and int(major) < 11 else ["."]
    workspaces = manifest.get("workspaces") or []
    if type(workspaces) == type({}):
        workspaces = workspaces.get("packages") or []
    return workspaces

def _js_new_model(manager, layout):
    return {"manager": manager, "layout": layout, "packages": {}, "nodes": {}, "importers": {}, "positions": {}, "unsupported": [], "skipped": {}}

def _js_add_package(model, name, version, url, integrity):
    key = name + "@" + version
    if model["manager"] in ["yarn", "npm", "bun"]:
        key = key + "+" + content_sha256(_json_encode([url, integrity, 1]))
    else:
        existing = model["packages"].get(key)
        if existing and existing["integrity"] != integrity:
            key = key + "+" + content_sha256(integrity)[:12]
    model["packages"][key] = {"name": name, "version": version, "url": url, "integrity": integrity}
    return key

def _js_stale(ctx, manager, member, name, declared, locked):
    where = member or "the root package"
    if locked == None:
        detail = "declares `" + name + "@" + declared + "`, which the lockfile does not contain"
    else:
        detail = "declares `" + name + "@" + declared + "`, but the lockfile records `" + locked + "`"
    _diagnostic_fail(
        "javascript.lockfile_stale",
        "lockfile",
        ctx["label"]["id"] + ": " + where + " " + detail + ". The lockfile must cover every manifest before Struo can fetch packages from it.",
        ["Update the lockfile with the native tool and commit it: `" + _JS_REPAIRS[manager] + "`"],
    )

def _js_check_members(ctx, manager, locked_members, manifest):
    declared = _js_expand_member_globs(ctx, _js_workspace_patterns(ctx, manifest, manager if manager == "pnpm" else ""))
    for member in declared:
        if member not in locked_members:
            _diagnostic_fail(
                "javascript.lockfile_stale",
                "lockfile",
                ctx["label"]["id"] + ": workspace member `" + member + "` is missing from the lockfile.",
                ["Update the lockfile with the native tool and commit it: `" + _JS_REPAIRS[manager] + "`"],
            )
    for member in locked_members:
        if member and member not in declared:
            _diagnostic_fail("javascript.lockfile_stale", "lockfile", ctx["label"]["id"] + ": locked workspace member `" + member + "` is no longer declared by the workspace.", ["Update the lockfile: `" + _JS_REPAIRS[manager] + "`"])

def _js_compare_specs(ctx, manager, member, declared, locked):
    for name in sorted(declared.keys()):
        if locked.get(name) != declared[name]:
            _js_stale(ctx, manager, member, name, declared[name], locked.get(name))
    for name in sorted(locked.keys()):
        if name not in declared:
            _diagnostic_fail("javascript.lockfile_stale", "lockfile", ctx["label"]["id"] + ": " + (member or "the root package") + " no longer declares `" + name + "`, but the lockfile still does.", ["Update the lockfile: `" + _JS_REPAIRS[manager] + "`"])

def _js_validate_edges(ctx, model):
    if "" not in model["importers"]:
        _diagnostic_fail("javascript.lockfile_incomplete", "lockfile", ctx["label"]["id"] + ": the lockfile has no root importer.", ["Regenerate the lockfile: `" + _JS_REPAIRS[model["manager"]] + "`"])
    parents = {}
    for owner, node in model["nodes"].items():
        for alias, ref in node["deps"].items():
            if alias not in (node.get("optional") or {}):
                if ref not in parents:
                    parents[ref] = []
                parents[ref].append(owner)
    failed = list(model["skipped"].keys())
    for index in range(len(model["nodes"]) + len(failed)):
        if index >= len(failed):
            break
        for owner in parents.get(failed[index]) or []:
            if owner in model["nodes"]:
                model["nodes"].pop(owner)
                model["skipped"]["node:" + owner] = True
                failed.append("node:" + owner)
    for owner, item in list(model["importers"].items()) + list(model["nodes"].items()):
        optional = item.get("optional") or {}
        for alias, ref in list(item["deps"].items()):
            exists = ref[len("node:"):] in model["nodes"] if ref.startswith("node:") else ref.startswith("link:") and ref[len("link:"):] in model["importers"]
            if exists:
                continue
            if alias in optional and (ref in model["skipped"] or ref.startswith("optional-peer:")):
                item["deps"].pop(alias)
                continue
            _diagnostic_fail("javascript.lockfile_incomplete", "lockfile", ctx["label"]["id"] + ": `" + (owner or "root") + "` requires `" + alias + "`, but its locked resolution is missing or incompatible with this platform.", ["Regenerate the lockfile with the native tool: `" + _JS_REPAIRS[model["manager"]] + "`"])

# pnpm-lock.yaml v9: `importers` hold each member's direct dependencies,
# `packages` the pins, and `snapshots` the per-peer instances and their edges.
def _js_pnpm_ref(model, alias, value, base):
    if value.startswith("link:"):
        return "link:" + _js_normalize(_js_join(base, value[len("link:"):]))
    if value.startswith("file:"):
        model["unsupported"].append(alias + "@" + value)
        return ""
    head = value.split("(")[0]
    if "@" in head[1:]:
        return "node:" + value
    return "node:" + alias + "@" + value

def _js_normalize(path):
    out = []
    for part in path.split("/"):
        if part in ["", "."]:
            continue
        if part == ".." and out and out[-1] != "..":
            out.pop()
        else:
            out.append(part)
    return "/".join(out)

def _js_check_workspace_link(ctx, manager, member, alias, spec, target):
    if spec.startswith("link:") or spec.startswith("workspace:."):
        return
    range = spec.removeprefix("workspace:")
    if "@" in range:
        _, range = _js_split_name(range)
    if spec.startswith("workspace:") and range in ["*", "^", "~"]:
        return
    version = str((_js_read_manifest(ctx, target) or {}).get("version") or "")
    accepted = _js_version_in_range(version, range)
    if accepted == None:
        _diagnostic_fail("javascript.workspace_range", "lockfile", "Workspace range `" + spec + "` needs native SemVer handling not supported by this reader.", ["Use the native package manager to install this workspace"])
    if not accepted:
        _js_stale(ctx, manager, member, alias, spec, "workspace version " + version)

def _js_read_pnpm(ctx, text, registries, platform):
    lock = yaml_decode(text) or {}
    workspace_config = yaml_decode((ctx.get("files") or {}).get("pnpm-workspace.yaml") or "{}") or {}
    unsupported = ["nodeLinker", "hoistPattern", "publicHoistPattern", "shamefullyHoist", "packageExtensions", "overrides", "patchedDependencies", "injectWorkspacePackages", "pnpmfile", "globalPnpmfile", "supportedArchitectures", "configDependencies"]
    policies = [key for key in unsupported if key in workspace_config]
    manifest_config = (_js_read_manifest(ctx, "") or {}).get("pnpm") or {}
    policies.extend(["package.json#pnpm." + key for key in unsupported if key in manifest_config])
    policies.extend(["pnpm-lock.yaml#" + key for key in ["overrides", "packageExtensions", "packageExtensionsChecksum"] if key in lock])
    files = ctx.get("files") or {}
    policies.extend([path for path in [".pnpmfile.cjs", ".pnpmfile.mjs"] if files.get(path) != None])
    ini_keys = {key.lower(): True for key in unsupported}
    for raw in (files.get(".npmrc") or "").replace("\r", "\n").split("\n"):
        line = raw.strip().strip("\ufeff").strip()
        if not line or line.startswith("#") or line.startswith(";"):
            continue
        key = _js_pnpm_ini_text(_js_pnpm_ini_text(line.split("=", 1)[0]).removesuffix("[]")).removesuffix("[]").replace("-", "").lower()
        if key in ini_keys:
            policies.append(key)
    if policies:
        _diagnostic_fail("javascript.resolution_configuration", "lockfile", "The pnpm graph reader does not implement these native layout policies or hooks: " + ", ".join(sorted(_unique(policies))) + ".", ["Remove unsupported policies and regenerate a compatible native lock, or resolve this workspace outside Struo"])
    if lock.get("catalogs") or workspace_config.get("catalog") or workspace_config.get("catalogs"):
        _diagnostic_fail("javascript.pnpm_catalog", "lockfile", "pnpm catalogs require native catalog freshness checks not implemented by this reader.", ["Use the native pnpm installer for catalog workspaces"])
    version = str(lock.get("lockfileVersion") or "")
    if version.split(".")[0] != "9":
        _diagnostic_fail("javascript.lockfile_version", "lockfile", ctx["label"]["id"] + ": pnpm-lock.yaml version `" + version + "` is not supported; Struo reads lockfile version 9 (pnpm 9 and later).", ["Regenerate the lockfile with pnpm 9 or later: `pnpm install --lockfile-only`"])
    model = _js_new_model("pnpm", "isolated")
    if lock.get("patchedDependencies"):
        _diagnostic_fail("javascript.unsupported_source", "lockfile", ctx["label"]["id"] + ": pnpm patchedDependencies require patch application, which this resolver does not implement yet.", ["Use the native installer for patched dependencies"])
    packages = lock.get("packages") or {}
    skipped = {}
    for key, entry in packages.items():
        name, version = _js_split_name(key)
        if not _js_package_ok(entry, platform):
            skipped[key] = True
            continue
        resolution = entry.get("resolution") or {}
        if resolution.get("type") == "git" or resolution.get("directory") or not resolution.get("integrity"):
            model["unsupported"].append(key)
            continue
        url = resolution.get("tarball") or _js_tarball_url(_js_registry_for(registries, name), name, version)
        model["packages"][key] = {"name": name, "version": version, "url": url, "integrity": resolution["integrity"]}
    for key, entry in (lock.get("snapshots") or {}).items():
        package_key = key.split("(")[0]
        if package_key in skipped:
            model["skipped"]["node:" + key] = True
        if package_key not in model["packages"]:
            continue
        deps = {}
        for field in ["dependencies", "optionalDependencies"]:
            for alias, value in ((entry or {}).get(field) or {}).items():
                ref = _js_pnpm_ref(model, alias, str(value), "")
                if ref:
                    deps[alias] = ref
        model["nodes"][key] = {"package": package_key, "name": _js_split_name(package_key)[0], "deps": deps, "optional": (entry or {}).get("optionalDependencies") or {}}
    model["importers"] = _js_pnpm_importers(lock, model)
    model["auto_install_peers"] = (lock.get("settings") or {}).get("autoInstallPeers", True)
    return model

def _js_pnpm_importers(lock, model = None):
    importers = {}
    for member, entry in (lock.get("importers") or {}).items():
        member = "" if member == "." else member
        deps = {}
        specifiers = {}
        for field in _JS_DEP_FIELDS:
            for alias, item in ((entry or {}).get(field) or {}).items():
                version = str(item.get("version") or "") if type(item) == "dict" else ""
                ref = _js_pnpm_ref(model, alias, version, member) if model != None or version.startswith("link:") else ""
                if type(item) != "dict":
                    continue
                specifiers[alias] = str(item.get("specifier") or "")
                if ref:
                    deps[alias] = ref
        importers[member] = {"deps": deps, "locked_specifiers": specifiers, "optional": (entry or {}).get("optionalDependencies") or {}, "declared": entry or {}}
    return importers

def _js_check_pnpm(ctx, model):
    for member, importer in model["importers"].items():
        manifest = _js_read_manifest(ctx, member)
        if manifest == None:
            continue
        locked = importer["locked_specifiers"]
        declared = _js_declared(manifest)
        if model["auto_install_peers"]:
            peers = _js_declared(manifest, ["peerDependencies"])
            peers.update(declared)
            declared = peers
        _js_compare_specs(ctx, "pnpm", member, declared, locked)
        for name, spec in declared.items():
            field = "optionalDependencies" if name in (manifest.get("optionalDependencies") or {}) else "dependencies" if name in (manifest.get("dependencies") or {}) or name not in (manifest.get("devDependencies") or {}) else "devDependencies"
            if name not in (importer["declared"].get(field) or {}):
                _js_stale(ctx, "pnpm", member, name, spec, "a different dependency field")
            ref = importer["deps"].get(name) or ""
            if ref.startswith("link:"):
                _js_check_workspace_link(ctx, "pnpm", member, name, spec, ref[len("link:"):])

# package-lock.json v2/v3: every `packages` key is the install path.
def _js_node_resolve(model, path, name):
    """The installed `name` Node.js resolution finds from package path `path`."""
    current = path
    for _ in range(_JS_FOREVER):
        candidate = _js_join(current, "node_modules/" + name)
        if candidate in model["positions"]:
            return model["positions"][candidate]
        if not current:
            return ""
        index = current.rfind("/node_modules/")
        if index >= 0:
            current = current[:index]
        elif current.startswith("node_modules/"):
            current = ""
        else:
            current = _js_dirname(current)
    return ""

def _js_read_npm(ctx, text, registries, platform):
    lock = json_decode(text)
    if lock.get("lockfileVersion") not in [2, 3]:
        _diagnostic_fail("javascript.lockfile_version", "lockfile", "Struo supports package-lock.json versions 2 and 3.", ["Regenerate with npm 7 or later"])
    model = _js_new_model("npm", "hoisted")
    packages = lock.get("packages")
    if packages == None:
        _diagnostic_fail("javascript.lockfile_version", "lockfile", ctx["label"]["id"] + ": package-lock.json has no `packages` section; Struo reads lockfile versions 2 and 3 (npm 7 and later).", ["Regenerate the lockfile with npm 7 or later: `npm install --package-lock-only`"])
    entries = {}
    licenses = {}
    for path, entry in packages.items():
        if "node_modules/" not in "/" + path:
            model["importers"][path] = {"deps": {}, "locked": _js_declared(_js_npm_normalize(entry), _JS_DEP_FIELDS + ["peerDependencies"])}
            continue
        if entry.get("link"):
            model["positions"][path] = "link:" + entry.get("resolved", "")
            continue
        if not _js_package_ok(entry, platform):
            model["positions"][path] = "skipped:" + path
            model["skipped"]["skipped:" + path] = True
            continue
        name = entry.get("name") or path.split("node_modules/")[-1]
        url = entry.get("resolved") or ""
        integrity = entry.get("integrity") or ""
        if not integrity or not (url.startswith("http") or url.startswith("file:")):
            model["unsupported"].append(path)
            continue
        key = _js_add_package(model, name, entry.get("version") or "", url, integrity)
        license = _dependency_inventory_license({}, entry.get("license"), "package-lock.json#packages.license")
        licenses[key] = license if key not in licenses or licenses[key] == license else {}
        model["nodes"][path] = {"package": key, "name": path.split("node_modules/")[-1], "deps": {}, "path": path, "optional": entry.get("optionalDependencies") or {}}
        model["positions"][path] = "node:" + path
        entries[path] = entry
    for key, license in licenses.items():
        model["packages"][key].update(license)
    for path, entry in entries.items():
        node = model["nodes"][path]
        for name in _js_declared(entry, _JS_PACKAGE_DEP_FIELDS):
            ref = _js_node_resolve(model, path, name)
            node["deps"][name] = ref or "missing:" + name
            if ((entry.get("peerDependenciesMeta") or {}).get(name) or {}).get("optional"):
                node["optional"][name] = True
                if not ref:
                    node["deps"][name] = "optional-peer:" + name
    for member, importer in model["importers"].items():
        manifest = _js_npm_normalize(packages.get(member) or {})
        importer["optional"] = manifest.get("optionalDependencies") or {}
        for name in _js_declared(manifest, _JS_DEP_FIELDS + ["peerDependencies"]):
            ref = _js_node_resolve(model, member, name)
            importer["deps"][name] = ref or "missing:" + name
            if ((manifest.get("peerDependenciesMeta") or {}).get(name) or {}).get("optional"):
                importer["optional"][name] = True
                if not ref:
                    importer["deps"][name] = "optional-peer:" + name
    return model

def _js_check_declared(ctx, manager, model):
    for member, importer in model["importers"].items():
        manifest = _js_read_manifest(ctx, member)
        if manifest == None:
            continue
        if manager == "npm":
            manifest = _js_npm_normalize(manifest)
        locked = importer["locked"]
        _js_compare_specs(ctx, manager, member, _js_declared(manifest, _JS_DEP_FIELDS + ["peerDependencies"]), locked)

# bun.lock: `workspaces` hold each member's declared dependencies and
# `packages` keys are hoisted install paths, `a/b` meaning a's nested b.
def _js_read_bun(ctx, text, registries, platform):
    lock = json_decode(text, trailing_commas = True)
    if lock.get("patchedDependencies") or (_js_read_manifest(ctx, "") or {}).get("patchedDependencies"):
        _diagnostic_fail("javascript.unsupported_source", "lockfile", "Bun patchedDependencies require patch application, which this reader does not implement.", ["Use the native Bun installer for patched dependencies"])
    if lock.get("lockfileVersion") not in [1, 2]:
        _diagnostic_fail("javascript.lockfile_version", "lockfile", "Struo supports bun.lock versions 1 and 2.", ["Regenerate the text lock with Bun"])
    model = _js_new_model("bun", "hoisted")
    members = {}
    for member, entry in (lock.get("workspaces") or {}).items():
        model["importers"][member] = {"deps": {}, "locked": _js_declared(entry, _JS_DEP_FIELDS + ["peerDependencies"]), "declared": entry}
        if member and entry.get("name"):
            members[entry["name"]] = member
    entries = {}
    for key, value in (lock.get("packages") or {}).items():
        spec = value[0]
        name, version = _js_split_name(spec)
        segments = key.split("/")
        path_parts = []
        index = 0
        for _ in range(_JS_FOREVER):
            if index >= len(segments):
                break
            segment = segments[index]
            if segment.startswith("@") and index + 1 < len(segments):
                segment = segment + "/" + segments[index + 1]
                index += 1
            index += 1
            if not path_parts and segment in members and index < len(segments):
                path_parts.append(members[segment])
            else:
                path_parts.append("node_modules/" + segment)
        path = "/".join(path_parts)
        if version.startswith("workspace:"):
            model["positions"][path] = "link:" + version[len("workspace:"):]
            continue
        info = value[2] if len(value) > 2 and type(value[2]) == type({}) else {}
        if not _js_package_ok(info, platform):
            model["positions"][path] = "skipped:" + path
            model["skipped"]["skipped:" + path] = True
            continue
        integrity = value[3] if len(value) > 3 else ""
        if not integrity or version.startswith("github:") or version.startswith("git"):
            model["unsupported"].append(spec)
            continue
        url = value[1] or _js_tarball_url(_js_registry_for(registries, name), name, version)
        if ":" in version:
            model["unsupported"].append(spec)
            continue
        key_id = _js_add_package(model, name, version, url, integrity)
        model["nodes"][path] = {"package": key_id, "name": path.split("node_modules/")[-1], "deps": {}, "path": path, "optional": info.get("optionalDependencies") or {}}
        model["positions"][path] = "node:" + path
        entries[path] = info
    for path, info in entries.items():
        node = model["nodes"][path]
        for name in _js_declared(info, _JS_PACKAGE_DEP_FIELDS):
            ref = _js_node_resolve(model, path, name)
            node["deps"][name] = ref or "missing:" + name
            if name in (info.get("optionalPeers") or []):
                node["optional"][name] = True
                if not ref:
                    node["deps"][name] = "optional-peer:" + name
    for member, importer in model["importers"].items():
        importer["optional"] = importer["declared"].get("optionalDependencies") or {}
        for name in _js_declared(importer["declared"], _JS_DEP_FIELDS + ["peerDependencies"]):
            ref = _js_node_resolve(model, member, name)
            importer["deps"][name] = ref or "missing:" + name
            if name in (importer["declared"].get("optionalPeers") or []):
                importer["optional"][name] = True
                if not ref:
                    importer["deps"][name] = "optional-peer:" + name
    return model

# yarn.lock v1 and Berry: entries keyed by descriptors. Neither records
# install positions, so the hoisted layout is computed from the exact edges.
def _js_yarn_normalize(manifest):
    fields = ["optionalDependencies", "dependencies", "devDependencies"]
    nontrivial = {}
    for field in fields:
        for name, spec in (manifest.get(field) or {}).items():
            if name not in nontrivial and spec and spec != "*":
                nontrivial[name] = spec
    normalized = dict(manifest)
    seen = {}
    for field in fields:
        normalized[field] = {}
        for name, spec in (manifest.get(field) or {}).items():
            if name not in seen:
                normalized[field][name] = nontrivial.get(name, spec)
                seen[name] = True
    return normalized

def _js_unquote(value):
    value = value.strip()
    if len(value) >= 2 and value[0] == "\"" and value[-1] == "\"":
        return json_decode(value)
    return value

def _js_yarn_value(value):
    value = value.strip()
    if value in ["true", "false"] or value and all([char in "0123456789" for char in value.elems()]):
        return True if value == "true" else False if value == "false" else int(value)
    return _js_unquote(value)

def _js_parse_yarn_classic(text):
    entries = []
    current = None
    section = ""
    for raw in text.replace("\r", "").split("\n"):
        if not raw.strip() or raw.lstrip().startswith("#"):
            continue
        indent = len(raw) - len(raw.lstrip(" "))
        line = raw.strip()
        if indent == 0:
            current = {"descriptors": [_js_unquote(part) for part in line.rstrip(":").split(", ")], "fields": {}, "dependencies": {}, "optionalDependencies": {}}
            entries.append(current)
            section = ""
        elif indent == 2 and current != None:
            if line.endswith(":"):
                section = _js_unquote(line[:-1])
                current.setdefault(section, {})
            else:
                section = ""
                key, _, value = line.partition(" ")
                current["fields"][_js_unquote(key)] = _js_yarn_value(value)
        elif indent == 4 and current != None and section:
            key, _, value = line.partition(" ")
            current[section][_js_unquote(key)] = _js_yarn_value(value)
        else:
            fail("Unsupported Yarn lock indentation; use a native-compatible v1 lock without deeper extension maps")
    return entries

def _js_yarn_descriptor_name(descriptor):
    name, range = _js_split_name(descriptor)
    return (name, range)

def _js_read_yarn_classic(ctx, text, registries, platform, manifest, members = None):
    model = _js_new_model("yarn", "hoisted")
    by_descriptor = {}
    for entry in _js_parse_yarn_classic(text):
        fields = entry["fields"]
        resolved = fields.get("resolved") or ""
        integrity = fields.get("integrity") or ""
        alias, range = _js_yarn_descriptor_name(entry["descriptors"][0])
        name = alias
        if range.startswith("npm:"):
            name = _js_split_name(range[len("npm:"):])[0]
        version = fields.get("version") or ""
        if not integrity and "#" in resolved:
            integrity = "sha1-hex:" + resolved.split("#")[-1]
        if not resolved.startswith("http") or not integrity:
            for descriptor in entry["descriptors"]:
                by_descriptor[descriptor] = ""
            model["unsupported"].append(entry["descriptors"][0])
            continue
        package = _js_add_package(model, name, version, resolved.split("#")[0], integrity)
        key = package + "+" + content_sha256(_json_encode([entry["dependencies"], entry["optionalDependencies"]]))
        model["nodes"][key] = {"package": package, "name": name, "deps": {}, "edges": dict(entry["dependencies"]), "optional": dict(entry["optionalDependencies"])}
        for descriptor in entry["descriptors"]:
            by_descriptor[descriptor] = key
    members = {member: _js_yarn_normalize(value) for member, value in (members if members != None else _js_yarn_members(ctx, manifest, "yarn")).items()}
    for member, member_manifest in members.items():
        workspaces = member_manifest.get("workspaces") or {}
        if type(workspaces) == "dict" and workspaces.get("nohoist"):
            _diagnostic_fail("javascript.yarn_layout", "lockfile", "Yarn Classic nohoist layouts in `" + (member or "the root package") + "` are not implemented by this graph reader.", ["Remove nohoist and regenerate the lock, or resolve this workspace outside Struo"])
    member_names = {(member_manifest or {}).get("name"): member for member, member_manifest in members.items() if member}
    for key, node in model["nodes"].items():
        for edges in [node.pop("edges"), node["optional"]]:
            for name, range in edges.items():
                target = by_descriptor.get(name + "@" + range)
                local = members.get(member_names.get(name)) or {}
                if name in member_names and _js_version_in_range(str(local.get("version") or ""), range) == True:
                    node["deps"][name] = "link:" + member_names[name]
                else:
                    node["deps"][name] = "node:" + target if target else "missing:" + name
    for member, member_manifest in members.items():
        deps = {}
        locked = {}
        for name, spec in _js_declared(member_manifest).items():
            target = by_descriptor.get(name + "@" + spec)
            local = members.get(member_names.get(name)) or {}
            if name in member_names and member_names[name] != member and _js_version_in_range(str(local.get("version") or ""), spec) == True:
                deps[name] = "link:" + member_names[name]
                locked[name] = spec
                continue
            if target != None:
                locked[name] = spec
                if target:
                    deps[name] = "node:" + target
        model["importers"][member] = {"deps": deps, "locked": locked, "optional": member_manifest.get("optionalDependencies") or {}}
    return model

def _js_yarn_members(ctx, manifest, manager):
    members = {"": manifest}
    for member in _js_expand_member_globs(ctx, _js_workspace_patterns(ctx, manifest, manager)):
        members[member] = _js_read_manifest(ctx, member)
    return members

def _js_berry_range(spec):
    return spec if ":" in spec else "npm:" + spec

def _js_berry_cache_file(ctx, cache_files, name, version, checksum):
    slug = name.replace("@", "").replace("/", "-") if name.startswith("@") else name
    if name.startswith("@"):
        slug = "@" + slug
    prefix = slug + "-npm-" + version + "-"
    suffix = "-" + checksum[:10] + ".zip"
    for file in cache_files:
        if file.startswith(prefix) and file.endswith(suffix):
            return file
    return ""

def _js_berry_conditions(conditions):
    out = {}
    if not conditions:
        return out
    if any([character in str(conditions or "") for character in ["(", ")", "|", "!"]]):
        _diagnostic_fail("javascript.yarn_conditions", "lockfile", "Complex Yarn platform conditions require the native Yarn installer.", ["Use the native Yarn installer"])
    for clause in str(conditions or "").split("&"):
        key, _, value = clause.strip().partition("=")
        if key == "libc":
            _diagnostic_fail("javascript.libc", "lockfile", "Yarn libc platform conditions require the native Yarn installer.", ["Use the native Yarn installer"])
        if key not in ["os", "cpu"] or not value or key in out or any([char not in "abcdefghijklmnopqrstuvwxyz0123456789_-" for char in value.elems()]):
            _diagnostic_fail("javascript.yarn_conditions", "lockfile", "Unsupported Yarn platform condition `" + str(conditions) + "`.", ["Use simple os/cpu equalities joined by &, or resolve this workspace outside Struo"])
        out[key] = [value]
    return out

def _js_read_berry(ctx, text, registries, platform, manifest):
    lock = yaml_decode(text) or {}
    if (lock.get("__metadata") or {}).get("version") not in [6, 8, 10]:
        _diagnostic_fail("javascript.lockfile_version", "lockfile", "Struo supports Yarn Berry lock metadata versions 6, 8 and 10.", ["Use a supported native Yarn version"])
    yarnrc = yaml_decode((ctx.get("files") or {}).get(".yarnrc.yml") or "{}") or {}
    linker = yarnrc.get("nodeLinker") or "pnp"
    if linker not in ["node-modules", "pnpm"]:
        _diagnostic_fail("javascript.yarn_linker", "lockfile", ctx["label"]["id"] + ": Yarn's `" + linker + "` linker writes `.pnp.cjs` at install time, which Struo cannot assemble from per-package fetches.", ["Set `nodeLinker: node-modules` (or `pnpm`) in .yarnrc.yml"])
    if yarnrc.get("nmHoistingLimits", "none") != "none" or yarnrc.get("nmSelfReferences", True) != True:
        _diagnostic_fail("javascript.yarn_layout", "lockfile", "Berry hoisting limits and disabled workspace self references are not implemented by this graph reader.", ["Use nmHoistingLimits: none and nmSelfReferences: true, or resolve this workspace outside Struo"])
    for member, member_manifest in _js_yarn_members(ctx, manifest, "berry").items():
        config = member_manifest.get("installConfig") or {}
        if config.get("hoistingLimits", "none") != "none" or config.get("selfReferences", True) != True:
            _diagnostic_fail("javascript.yarn_layout", "lockfile", "Berry installConfig layout overrides in `" + (member or "the root package") + "` are not implemented by this graph reader.", ["Remove installConfig hoistingLimits/selfReferences overrides, or resolve this workspace outside Struo"])
    cache_dir = yarnrc.get("cacheFolder") or ".yarn/cache"
    cache_files = host_read_dir(_js_owner_path(ctx, cache_dir))
    model = _js_new_model("berry", "isolated" if linker == "pnpm" else "hoisted")
    by_descriptor = {}
    workspace_entries = {}
    raw_edges = {}
    for descriptors, entry in lock.items():
        if descriptors == "__metadata":
            continue
        resolution = str(entry.get("resolution") or "")
        name, reference = _js_split_name(resolution)
        if reference.startswith("workspace:"):
            member = reference[len("workspace:"):]
            member = "" if member == "." else member
            workspace_entries[member] = entry
            for descriptor in descriptors.split(", "):
                by_descriptor[descriptor] = "link:" + member
            continue
        version = str(entry.get("version") or "")
        if not _js_package_ok(_js_berry_conditions(entry.get("conditions")), platform):
            ref = "skipped:" + resolution
            model["skipped"][ref] = True
            for descriptor in descriptors.split(", "):
                by_descriptor[descriptor] = ref
            continue
        checksum = str(entry.get("checksum") or "")
        if not reference.startswith("npm:") or not checksum:
            model["unsupported"].append(resolution)
            continue
        checksum = checksum.split("/")[-1]
        file = _js_berry_cache_file(ctx, cache_files, name, version, checksum)
        if not file:
            _diagnostic_fail("javascript.yarn_cache_missing", "lockfile", ctx["label"]["id"] + ": `" + resolution + "` is not in " + cache_dir + ". Yarn's lockfile checksum covers Yarn's cache archive, not the registry tarball, so Struo fetches Berry packages only from a committed cache.", ["Commit the Yarn cache (zero-installs): set `enableGlobalCache: false` in .yarnrc.yml and run `yarn install`"])
        key = _js_add_package(model, name, version, _js_join(cache_dir, file), "sha512:" + checksum)
        model["packages"][key]["strip_components"] = 1 + len(name.split("/"))
        model["nodes"][key] = {"package": key, "name": name, "locator": resolution, "deps": {}, "peers": entry.get("peerDependencies") or {}, "peer_meta": entry.get("peerDependenciesMeta") or {}, "optional": {alias: True for alias, meta in (entry.get("dependenciesMeta") or {}).items() if meta.get("optional")}}
        raw_edges[key] = entry.get("dependencies") or {}
        for descriptor in descriptors.split(", "):
            by_descriptor[descriptor] = "node:" + key
    for key, edges in raw_edges.items():
        for alias, range in edges.items():
            ref = by_descriptor.get(alias + "@" + str(range))
            model["nodes"][key]["deps"][alias] = ref or "missing:" + alias
    for member, entry in workspace_entries.items():
        deps = {}
        locked = {}
        for alias, range in (entry.get("dependencies") or {}).items():
            locked[alias] = str(range)
            ref = by_descriptor.get(alias + "@" + str(range))
            deps[alias] = ref or "missing:" + alias
        model["importers"][member] = {"deps": deps, "locked": locked, "optional": {alias: True for alias, meta in (entry.get("dependenciesMeta") or {}).items() if meta.get("optional")}}
    _js_bind_berry_peers(ctx, model)
    return model

def _js_bind_berry_peers(ctx, model):
    original_deps = {key: dict(node["deps"]) for key, node in model["nodes"].items()}
    queue = [(ref, importer["deps"], "", "") for importer in model["importers"].values() for ref in importer["deps"].values()]
    seen = {}
    for index in range(_JS_FOREVER):
        if index >= len(queue):
            break
        ref, environment, parent_name, parent_ref = queue[index]
        if not ref.startswith("node:") or ref[len("node:"):] not in model["nodes"]:
            continue
        key = ref[len("node:"):]
        node = model["nodes"][key]
        bindings = {}
        for peer, spec in node["peers"].items():
            provider = environment.get(peer) or ""
            if not provider and peer == parent_name:
                provider = parent_ref
            if not provider:
                provider = original_deps[key].get(peer) or ""
            if not provider.startswith("node:") and not provider.startswith("link:"):
                if not (node["peer_meta"].get(peer) or {}).get("optional"):
                    _diagnostic_fail("javascript.yarn_peer_context", "lockfile", "Yarn peer `" + peer + "` of `" + key + "` is not provided by its parent context.", ["Use the native Yarn installer for unresolved peers"])
                provider = "optional-peer:" + peer
                node["optional"][peer] = True
            bindings[peer] = provider
        if key in seen:
            if seen[key] != bindings:
                _diagnostic_fail("javascript.yarn_peer_context", "lockfile", "Yarn package `" + key + "` needs multiple contextual peer instances.", ["Use the native Yarn installer for contextual peer virtualization"])
            continue
        seen[key] = bindings
        node["deps"].update(bindings)
        child_environment = dict(original_deps[key])
        child_environment.update(bindings)
        queue.extend([(child, child_environment, node["name"], ref) for child in original_deps[key].values()])

def _js_check_berry(ctx, model):
    for member, importer in model["importers"].items():
        manifest = _js_read_manifest(ctx, member)
        if manifest == None:
            continue
        locked = importer["locked"]
        _js_compare_specs(ctx, "berry", member, {name: _js_berry_range(spec) for name, spec in _js_declared(manifest).items()}, locked)

def _js_check_yarn_classic(ctx, model, manifest):
    for member, member_manifest in _js_yarn_members(ctx, manifest, "yarn").items():
        locked = model["importers"].get(member, {}).get("locked") or {}
        for name, spec in _js_declared(_js_yarn_normalize(member_manifest or {})).items():
            if name not in locked:
                _js_stale(ctx, "yarn", member, name, spec, None)

# Closures: what one member needs installed. A member reaches its own
# dependencies, the root member's (Node.js finds them by walking up), and
# the full closure of every workspace member it links.
def _js_closure(model, member):
    nodes = {}
    members = {}
    queue = [("member", member)]
    if member:
        queue.append(("member", ""))
    for index in range(_JS_FOREVER):
        if index >= len(queue):
            break
        kind, key = queue[index]
        if kind == "member":
            if key in members or key not in model["importers"]:
                continue
            members[key] = True
            refs = model["importers"][key]["deps"].values()
        else:
            if key in nodes or key not in model["nodes"]:
                continue
            nodes[key] = True
            refs = model["nodes"][key]["deps"].values()
        for ref in refs:
            if ref.startswith("link:"):
                queue.append(("member", ref[len("link:"):]))
            else:
                queue.append(("node", ref[len("node:"):]))
    return (sorted(nodes.keys()), sorted(members.keys()))

# pnpm's virtual store directory name for a snapshot key.
def _js_store_dir(key):
    name = key.replace("/", "+").replace("\\", "+").replace(":", "+")
    for ch in ["*", "?", "\"", "<", ">", "|", "#"]:
        name = name.replace(ch, "+")
    if "(" in name:
        if name.endswith(")"):
            name = name[:-1]
        name = name.replace(")(", "_").replace("(", "_").replace(")", "_")
    if len(name) > 120 or name != name.lower():
        name = name[:93] + "_" + content_sha256(name)[:26]
    return name

def _js_isolated_plan(model, nodes, members):
    copies = []
    links = []
    bins = []
    content = {}
    for key in nodes:
        node = model["nodes"][key]
        content[key] = "node_modules/.pnpm/" + _js_store_dir(key) + "/node_modules/" + node["name"]
        copies.append((content[key], node["package"]))
    for key in nodes:
        node = model["nodes"][key]
        base = "node_modules/.pnpm/" + _js_store_dir(key) + "/node_modules"
        for alias, ref in sorted(node["deps"].items()):
            if alias == node["name"]:
                continue
            path = base + "/" + alias
            target = content.get(ref[len("node:"):]) if ref.startswith("node:") else ref[len("link:"):]
            if target != None:
                links.append((path, _js_relative(_js_dirname(path), target)))
                bins.append((base, alias))
    hoisted = {}
    for key in nodes:
        name = model["nodes"][key]["name"]
        if name not in hoisted:
            hoisted[name] = key
    for name, key in sorted(hoisted.items()):
        path = "node_modules/.pnpm/node_modules/" + name
        links.append((path, _js_relative(_js_dirname(path), content[key])))
    for member in members:
        for alias, ref in sorted(model["importers"][member]["deps"].items()):
            path = _js_join(member, "node_modules/" + alias)
            target = content.get(ref[len("node:"):]) if ref.startswith("node:") else ref[len("link:"):]
            if target == None:
                continue
            links.append((path, _js_relative(_js_dirname(path), target)))
            bins.append((_js_join(member, "node_modules"), alias))
    return (copies, links, bins)

# Yarn's hoisting: place each package at the highest node_modules where it
# neither conflicts with another version nor changes what an already placed
# package resolves.
def _js_hoist(model, nodes, members):
    placed = {}
    passed = {}
    queue = []
    for member in members:
        for alias, ref in sorted(model["importers"][member]["deps"].items()):
            queue.append((member, alias, ref))
    for index in range(_JS_FOREVER):
        if index >= len(queue):
            break
        parent, alias, ref = queue[index]
        if ref.startswith("link:"):
            path = _js_join(parent, "node_modules/" + alias)
            if path not in placed:
                placed[path] = ref
            continue
        levels = []
        current = parent
        for _ in range(_JS_FOREVER):
            levels.append(_js_join(current, "node_modules"))
            if not current:
                break
            cut = current.rfind("/node_modules/")
            current = current[:cut] if cut >= 0 else ("" if current.startswith("node_modules/") else _js_dirname(current))
        chosen = ""
        reused = False
        for level in levels:
            path = level + "/" + alias
            existing = placed.get(path)
            if existing == ref:
                chosen = path
                reused = True
                break
            if existing != None or (path in passed and passed[path] != ref):
                break
            chosen = path
        if not reused:
            placed[chosen] = ref
            key = ref[len("node:"):]
            for dep_alias, dep_ref in sorted(model["nodes"][key]["deps"].items()):
                queue.append((chosen, dep_alias, dep_ref))
        for level in levels:
            path = level + "/" + alias
            if path == chosen:
                break
            passed[path] = ref
    return placed

def _js_hoisted_plan(model, nodes, members):
    copies = []
    links = []
    bins = []
    if model["positions"]:
        wanted = {key: True for key in nodes}
        linked = {member: True for member in members}
        placed = {}
        for path, ref in model["positions"].items():
            if ref.startswith("node:") and ref[len("node:"):] in wanted:
                placed[path] = ref
            elif ref.startswith("link:") and ref[len("link:"):] in linked:
                placed[path] = ref
    else:
        placed = _js_hoist(model, nodes, members)
    for path, ref in sorted(placed.items()):
        if ref.startswith("node:"):
            copies.append((path, model["nodes"][ref[len("node:"):]]["package"]))
        else:
            links.append((path, _js_relative(_js_dirname(path), ref[len("link:"):])))
        directory = path[:path.rfind("/node_modules/") + len("/node_modules")] if "/node_modules/" in path else "node_modules"
        bins.append((directory, path[len(directory) + 1:]))
    return (copies, links, bins)

def _js_member_bins(ctx, model, members, links, bins):
    """Explicit `.bin` links for workspace members, whose files Struo does not copy."""
    out = []
    manifests = {}
    for directory, alias in bins:
        for path, target in links:
            if path != directory + "/" + alias:
                continue
            member = _js_normalize(_js_join(_js_dirname(path), target))
            if member not in model["importers"]:
                continue
            if member not in manifests:
                manifests[member] = _js_read_manifest(ctx, member) or {}
            for name, file in _js_bin_entries(manifests[member]).items():
                link = directory + "/.bin/" + name
                out.append((link, _js_relative(directory + "/.bin", _js_join(member, file))))
    return out

def _js_bin_entries(manifest):
    bin = manifest.get("bin")
    if type(bin) == type(""):
        return {_js_package_name_basename(manifest.get("name") or ""): bin}
    return {_js_package_name_basename(name): file for name, file in (bin or {}).items()}

def _js_check_path(ctx, path):
    if "\t" in path or "\n" in path or path.startswith("/") or ".." in path.split("/"):
        fail(ctx["label"]["id"] + ": lockfile path `" + path + "` is not a safe relative path")

def _js_member_target(member):
    encoded = member.replace("%", "%25").replace("+", "%2B").replace(":", "%3A").replace("\\", "%5C").replace("/", "+")
    return (encoded + ".node_modules") if member else "node_modules"

def _js_package_target(model, key):
    package = model["packages"][key]
    if package.get("target"):
        return package["target"]
    suffix = key[len(package["name"] + "@" + package["version"]):]
    return "js." + _js_safe(package["name"]) + "@" + package["version"] + suffix

def _js_canonical_name(name):
    parts = name.removeprefix("@").split("/")
    return len(parts) == (2 if name.startswith("@") else 1) and all([
        part and part not in [".", ".."] and all([char in "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-._~" for char in part.elems()])
        for part in parts
    ])

def _js_dependency_inventory(ctx, package):
    url = package["url"]
    remote = "://" in url
    source = _dependency_inventory_url(url) if remote else "path:" + _js_normalize(_js_join(ctx["label"]["package"], url))
    name = package["name"]
    version = package["version"]
    public = _js_canonical_name(name) and version == version.strip() and _js_semver_parse(version) != None and source == _js_tarball_url(_JS_DEFAULT_REGISTRY, name, version)
    record = _dependency_inventory_record(ctx, "javascript.v1", "npm", package["name"], package["version"],
        source = "https://registry.npmjs.org" if public else source,
        osv_ecosystem = "npm" if public and package["integrity"] else "")
    return _dependency_inventory_license(record, package.get("license_declaration"), package.get("license_provenance"))

def _javascript_dependencies_resolver(ctx):
    graph, _ = _js_resolve_dependencies(ctx)
    if ctx["attrs"].get("_default_build") == False:
        graph["roots"] = []
    return graph

def _js_resolve_dependencies(ctx, modeled_root_prepare = ""):
    files = dict(ctx.get("files") or {})
    attrs = ctx.get("attrs") or {}
    native_attrs = sorted([name for name in _JS_NATIVE_INSTALL_ATTRS if name in attrs])
    if native_attrs:
        _diagnostic_fail("javascript.native_install_attribute", native_attrs[0], "Graph-owned javascript_dependencies does not execute a native installer; unsupported native-install attributes: " + ", ".join(native_attrs) + ".", ["Remove these attributes and use the root package.json, native lockfile and supported registry/workspace configuration"])
    ctx = dict(ctx, _source_reads = {}, _source_directories = {})
    for path in ["package.json", "pnpm-workspace.yaml", ".pnpmfile.cjs", ".pnpmfile.mjs", ".yarnrc", ".yarnrc.yml", ".npmrc", "bunfig.toml"] + [name for name, _ in _JS_LOCKFILES]:
        if path not in files and host_file_exists(_js_owner_path(ctx, path)):
            files[path] = host_file_read(_js_owner_path(ctx, path))
        _js_record_read(ctx, path, files.get(path))
    ctx = dict(ctx, files = files)
    manifest = _js_read_manifest(ctx, "")
    lockfile = attrs.get("lockfile") or ""
    if not lockfile:
        present = [name for name, _ in _JS_LOCKFILES if files.get(name) != None]
        if len(present) != 1:
            _diagnostic_fail("javascript.lockfile", "lockfile", ctx["label"]["id"] + ": expected exactly one of pnpm-lock.yaml, package-lock.json, bun.lock or yarn.lock next to the root package.json, found " + (", ".join(present) or "none") + ".", ["Set `lockfile` to the lockfile Struo should read"])
        lockfile = present[0]
    _js_check_path(ctx, lockfile)
    if lockfile not in files and host_file_exists(_js_owner_path(ctx, lockfile)):
        files[lockfile] = host_file_read(_js_owner_path(ctx, lockfile))
    text = files.get(lockfile)
    _js_record_read(ctx, lockfile, text)
    mode = attrs.get("resolution") or "frozen"
    if mode == "update":
        return (_js_registry_resolution(ctx, lockfile, text), None)
    if mode != "frozen":
        _diagnostic_fail("javascript.resolution_mode", "resolution", "Unknown JavaScript resolution mode `" + mode + "`.", ["Use `frozen` or `update`"])
    for path in [".npmrc", ".yarnrc", ".yarnrc.yml", "bunfig.toml"]:
        if files.get(path) != None:
            _javascript_validate_configuration(ctx, path, files[path])
    if text == None:
        fail(ctx["label"]["id"] + ": lockfile `" + lockfile + "` must be included in resolver_inputs")
    registries = _js_registries(files.get(".npmrc") or "")
    platform = _js_host_platform()
    name = _basename(lockfile)
    if name == "pnpm-lock.yaml":
        model = _js_read_pnpm(ctx, text, registries, platform)
        _js_check_pnpm(ctx, model)
        _js_check_members(ctx, "pnpm", model["importers"], manifest)
    elif name == "package-lock.json":
        model = _js_read_npm(ctx, text, registries, platform)
        _js_check_declared(ctx, "npm", model)
        _js_check_members(ctx, "npm", model["importers"], manifest)
    elif name == "bun.lock":
        model = _js_read_bun(ctx, text, registries, platform)
        _js_check_declared(ctx, "bun", model)
        _js_check_members(ctx, "bun", model["importers"], manifest)
    elif name == "yarn.lock" and "__metadata:" in text:
        model = _js_read_berry(ctx, text, registries, platform, manifest)
        _js_check_berry(ctx, model)
        _js_check_members(ctx, "berry", model["importers"], manifest)
    elif name == "yarn.lock":
        model = _js_read_yarn_classic(ctx, text, registries, platform, manifest)
        _js_check_yarn_classic(ctx, model, manifest)
    else:
        fail(ctx["label"]["id"] + ": unsupported lockfile `" + lockfile + "`")
    if model["unsupported"]:
        _diagnostic_fail("javascript.unsupported_source", "lockfile", ctx["label"]["id"] + ": these locked packages come from sources Struo cannot fetch by content hash yet (git, local file, or no integrity): " + ", ".join(sorted(model["unsupported"])[:10]), ["Depend on supported registry releases or resolve this workspace outside Struo"])
    _js_validate_edges(ctx, model)
    return (_js_dependency_targets(ctx, model, lockfile, modeled_root_prepare = modeled_root_prepare), model)

def _js_dependency_targets(ctx, model, lockfile, only_member = None, modeled_root_prepare = ""):
    targets = []
    roots = []
    used = {}
    selected = {}
    for member in sorted(model["importers"].keys()):
        if only_member != None and member != only_member:
            continue
        nodes, members = _js_closure(model, member)
        selected.update({key: True for key in nodes})
        for linked_member in members:
            manifest = _js_read_manifest(ctx, linked_member) or {}
            scripts = manifest.get("scripts") or {}
            hooks = ["preinstall", "install", "postinstall", "prepare"] + (["prepublish"] if model["manager"] in ["yarn", "npm"] and not linked_member else [])
            if model["manager"] == "pnpm" or model["manager"] in ["npm", "bun"] and not linked_member:
                hooks.extend(["preprepare", "postprepare"])
            if model["manager"] == "pnpm" and not linked_member:
                hooks.append("pnpm:devPreinstall")
            declared_hooks = [name for name in hooks if scripts.get(name)]
            if len(model["importers"]) == 1 and not linked_member and "prepare" in declared_hooks and scripts["prepare"] == modeled_root_prepare:
                declared_hooks.remove("prepare")
            if declared_hooks:
                _diagnostic_fail("javascript.lifecycle_scripts", "lockfile", "Workspace lifecycle scripts in `" + _js_join(linked_member, "package.json") + "` are not implemented by graph-owned package materialization: " + ", ".join(declared_hooks) + ".", ["Model the required build as an explicit target or resolve this workspace outside Struo"])
            binding = _js_join(linked_member, "binding.gyp")
            exists = host_path_exists(_js_owner_path(ctx, binding)) if model["manager"] == "pnpm" else host_file_exists(_js_owner_path(ctx, binding))
            if exists:
                if not scripts.get("preinstall") and not scripts.get("install") and not (model["manager"] == "npm" and manifest.get("gypfile") == False):
                    _diagnostic_fail("javascript.implicit_node_gyp", "lockfile", "Workspace package `" + _js_join(linked_member, "package.json") + "` has binding.gyp and may require an implicit node-gyp build; native toolchain inputs and workspace output ownership are not modeled.", ["Model the native build as an explicit target with declared tools and outputs before using this workspace"])
            elif not host_path_exists(_js_owner_path(ctx, binding)):
                _js_record_read(ctx, binding, None)
        if model["layout"] == "isolated":
            copies, links, bins = _js_isolated_plan(model, nodes, members)
            copy_nodes = {"node_modules/.pnpm/" + _js_store_dir(key) + "/node_modules/" + model["nodes"][key]["name"]: key for key in nodes}
        else:
            copies, links, bins = _js_hoisted_plan(model, nodes, members)
            positions = model["positions"] or _js_hoist(model, nodes, members)
            copy_nodes = {path: ref[len("node:"):] for path, ref in positions.items() if ref.startswith("node:")}
        links = links + _js_member_bins(ctx, model, members, links, bins)
        plan = []
        deps = []
        for path, package in copies:
            _js_check_path(ctx, path)
            target = _js_package_target(model, package)
            used[package] = target
            deps.append(target)
            plan.append("C\t" + path + "\t" + target)
            if model["manager"] == "berry":
                plan.append("Y\t" + path + "\t" + _json_encode(model["nodes"][copy_nodes[path]]["locator"]))
        for path, target in links:
            _js_check_path(ctx, path)
            plan.append("L\t" + path + "\t" + target)
        for directory, alias in bins:
            plan.append("B\t" + directory + "\t" + alias)
        name = _js_member_target(member)
        roots.append(name)
        targets.append({
            "name": name,
            "kind": "javascript_node_modules",
            "deps": ["./" + target for target in _unique(sorted(deps))],
            "srcs": [],
            "attrs": {
                "member": member,
                "_dependency_inventory": _dependency_inventory_record(ctx, "javascript.v1"),
                "package_manager": model["manager"],
                "_installation": ctx["label"]["id"],
                "_plan": plan,
                "_copy_nodes": copy_nodes,
                "_affected_srcs": [lockfile, ".npmrc", ".yarnrc", ".yarnrc.yml", "pnpm-workspace.yaml", "bunfig.toml"] + [_js_join(path, "package.json") for path in members],
                "_workspace_bins": sorted(_unique([_js_normalize(_js_join(path, file)) for path in members for file in _js_bin_entries(_js_read_manifest(ctx, path) or {}).values()])),
                "_workspace_manifests": [_js_join(path, "package.json") for path in members],
                "_yarn_launcher": _js_yarn_launcher(ctx) if model["manager"] in ["yarn", "berry"] else "",
            },
        })
    for package, target in sorted(used.items()):
        entry = model["packages"][package]
        if entry.get("target"):
            continue
        targets.append({
            "name": target,
            "kind": "javascript_package",
            "deps": [],
            "srcs": [],
            "attrs": {
                "package_name": entry["name"],
                "_dependency_inventory": _js_dependency_inventory(ctx, entry),
                "version": entry["version"],
                "url": entry["url"],
                "integrity": entry["integrity"],
                "strip_components": entry.get("strip_components", 1),
            },
        })
    build_targets, builds = _js_lifecycle_targets(ctx, model, sorted(selected))
    for target in targets:
        if target["kind"] != "javascript_node_modules":
            continue
        paths = target["attrs"].pop("_copy_nodes")
        required = {}
        plan = []
        for line in target["attrs"]["_plan"]:
            if line.startswith("C\t"):
                key = paths[line.split("\t")[1]]
                required[builds[key]] = True
                line = line + "\t" + builds[key] + "\t" + key
            plan.append(line)
        target["attrs"]["_plan"] = plan
        target["dependencies"] = {"builds": ["./" + name for name in sorted(required)]}
    targets.extend(build_targets)
    return {"targets": targets, "roots": roots, "attrs": {"_package_manager": model["manager"], "_lockfile": lockfile}}

def _js_node(ctx):
    requested = _configured_attr(ctx, "node", "node")
    resolved = _resolve_host_executable(requested)
    if not resolved:
        fail(ctx["label"]["id"] + ": Node.js executable `" + requested + "` was not found")
    return resolved

def _js_node_identity(node):
    return node + "\x00" + host_file_sha256(node)

def _js_fetch(ctx, url, integrity, destination, strip_components):
    if "://" in url and "@" in url.split("://", 1)[1].split("/", 1)[0]:
        _diagnostic_fail("javascript.registry_credentials", "lockfile", "Registry URLs must not contain credentials.", ["Use the native installer with private registry authentication"])
    format = "tar.gz"
    if integrity.startswith("sha512:"):
        integrity = {"sha512": integrity[len("sha512:"):]}
        format = "zip"
    elif integrity.startswith("sha1-hex:"):
        integrity = {"sha1": integrity[len("sha1-hex:"):]}
    if url.startswith("file:") and not url.startswith("file://"):
        path = url[len("file:"):]
        url = "file://" + (path if path.startswith("/") else _js_owner_path(ctx, path))
    if not (url.startswith("http:") or url.startswith("https:") or url.startswith("file:")):
        url = "file://" + _js_owner_path(ctx, url)
    download(
        urls = [url],
        destination = destination,
        integrity = integrity,
        extract = format,
        strip_components = strip_components,
        display_name = "Fetch " + _configured_attr(ctx, "package_name", "") + "@" + _configured_attr(ctx, "version", ""),
        identifier = ctx["label"]["id"] + ":fetch",
    )

def _javascript_package_impl(ctx):
    root = ctx["build_dir"] + "/package"
    _js_fetch(ctx, _configured_attr(ctx, "url", ""), _configured_attr(ctx, "integrity", ""), root, _configured_attr(ctx, "strip_components", 1))
    return {"label_id": ctx["label"]["id"], "target_kind": "javascript_package", "javascript_package_root": root, "materialize_before_dependent_analysis": True}

def _javascript_node_modules_impl(ctx):
    package = ctx["label"]["package"]
    owner = _configured_attr(ctx, "_unavailable_owner", "")
    if owner:
        _diagnostic_fail("javascript.layout_unavailable", "deps", "Could not materialize the locked dependency layout.", ["Run `struo query validate-workspace` and fix the lockfile diagnostics for `" + _js_join(package, owner) + "`"])
    lines, inputs = _js_materialization_lines(ctx)
    inputs.extend([dep["javascript_lockfile"] for dep in ctx["deps_by_role"].get("resolution", [])])
    node = _js_node(ctx)
    root = ctx["build_dir"] + "/root"
    plan = ctx["scratch_dir"] + "/layout.tsv"
    script = ctx["scratch_dir"] + "/struo_javascript_layout.mjs"
    write_path(plan, "\n".join(lines) + "\n")
    write_path(script, _JS_LAYOUT_SCRIPT)
    run_action(
        display_name = "Link node_modules · " + (_configured_attr(ctx, "member", "") or "root"),
        argv = [node, script, plan, execution_path(root)] + (["--lifecycle"] if ctx["deps_by_role"].get("builds") else []),
        inputs = _unique([plan, script] + inputs),
        outputs = [root],
        clean_paths = [root],
        toolchain_identity = "struo.javascript.layout.v1\x00" + _js_node_identity(node),
        identifier = ctx["label"]["id"] + ":layout",
    )
    manager = _configured_attr(ctx, "package_manager", "npm")
    executable_name = "yarn" if manager == "berry" else manager
    launcher = _configured_attr(ctx, "_yarn_launcher", "")
    if launcher:
        absolute = _js_owner_path(ctx, launcher)
        if not host_file_exists(absolute) or host_symlink_target(absolute) or not host_path_is_within(absolute, _js_owner_path(ctx, "")):
            fail(ctx["label"]["id"] + ": yarnPath must be a regular file inside its package, not a symlink")
        executable = absolute
        identity = "struo.javascript.manager\x00yarn\x00" + launcher + "\x00" + host_file_sha256(executable)
    else:
        executable = _resolve_host_executable(executable_name) or ""
        identity = "struo.javascript.manager\x00" + executable_name + "\x00" + executable
    sources = [_js_join(package, path) for path in _configured_attr(ctx, "_workspace_manifests", [])]
    if manager == "pnpm":
        for path in ["pnpm-workspace.yaml", ".npmrc"]:
            absolute = _js_owner_path(ctx, path)
            if not host_file_exists(absolute, no_follow = True):
                if host_path_exists(absolute) or host_symlink_target(absolute):
                    fail(ctx["label"]["id"] + ": " + path + " must be a regular file inside its package, not a symlink")
                continue
            if not host_path_is_within(absolute, _js_owner_path(ctx, "")):
                fail(ctx["label"]["id"] + ": " + path + " must stay inside its package")
            _javascript_validate_configuration(ctx, path, host_file_read(absolute))
            sources.append(_js_join(package, path))
    return {
        "label_id": ctx["label"]["id"],
        "target_kind": "javascript_node_modules",
        "javascript_root": root,
        "javascript_source_root": package,
        "node_modules": _js_join(root, _js_join(_configured_attr(ctx, "member", ""), "node_modules")),
        "javascript_tools": {"name": executable_name, "executable": executable, "staged_launcher": launcher, "identity": identity, "ignore_workspace": manager == "pnpm" and not host_file_exists(_js_owner_path(ctx, "pnpm-workspace.yaml"))},
        "javascript_sources": _unique(sources),
        "javascript_workspace_bins": _configured_attr(ctx, "_workspace_bins", []),
        "installation": _configured_attr(ctx, "_installation", "") or ctx["label"]["id"],
        "javascript_dependency_set": True,
    }

def _javascript_dependencies_impl(ctx):
    return {"label_id": ctx["label"]["id"], "target_kind": "javascript_dependencies", "members": [dep["label_id"] for dep in ctx["deps"]]}

_JS_LAYOUT_SCRIPT = '''import fs from "node:fs"
import path from "node:path"

const [planFile, root, lifecycle] = process.argv.slice(2)
const plan = fs.readFileSync(planFile, "utf8").split("\\n").filter(Boolean).map(line => line.split("\\t"))

function copyTree(from, to) {
  fs.mkdirSync(to, { recursive: true })
  for (const entry of fs.readdirSync(from, { withFileTypes: true }).sort((a, b) => a.name < b.name ? -1 : 1)) {
    const source = path.join(from, entry.name)
    const destination = path.join(to, entry.name)
    if (entry.isDirectory()) copyTree(source, destination)
    else if (entry.isFile()) {
      fs.copyFileSync(source, destination, fs.constants.COPYFILE_FICLONE)
      fs.chmodSync(destination, fs.statSync(source).mode & 0o111 ? 0o755 : 0o644)
    } else if (entry.isSymbolicLink()) fs.symlinkSync(fs.readlinkSync(source), destination)
  }
}

function link(file, target) {
  fs.mkdirSync(path.dirname(file), { recursive: true })
  fs.rmSync(file, { force: true, recursive: true })
  fs.symlinkSync(target, file)
}

function bins(manifest) {
  if (typeof manifest.bin === "string") return { [String(manifest.name).split("/").pop()]: manifest.bin }
  const out = {}
  for (const [name, file] of Object.entries(manifest.bin || {})) out[name.split("/").pop()] = file
  return out
}

fs.rmSync(root, { recursive: true, force: true })
fs.mkdirSync(root, { recursive: true })
for (const [kind, file, source] of plan) {
  if (kind !== "C") continue
  if (lifecycle === "--programs" && (fs.existsSync(path.join(root, file)) || fs.existsSync(path.join(source, "node_modules"))))
    throw Error(`Overlapping package directory: ${file}`)
  const manifest = JSON.parse(fs.readFileSync(path.join(source, "package.json"), "utf8"))
  if (!lifecycle && ["preinstall", "install", "postinstall"].some(name => manifest.scripts?.[name]))
    throw Error(`Package ${manifest.name} requires lifecycle scripts; use the native installer`)
  if (!lifecycle && fs.existsSync(path.join(source, "binding.gyp")))
    throw Error(`Package ${manifest.name} requires a native build; use the native installer`)
  copyTree(source, path.join(root, file))
}
for (const [kind, file, target] of plan) if (kind === "L") link(path.join(root, file), target)
const taken = new Set(plan.filter(([kind]) => kind === "L").map(([, file]) => file))
for (const [kind, directory, alias] of plan) {
  if (kind !== "B") continue
  const manifestPath = path.join(root, directory, alias, "package.json")
  let manifest
  try { manifest = JSON.parse(fs.readFileSync(manifestPath, "utf8")) } catch { continue }
  for (const [name, file] of Object.entries(bins(manifest)).sort()) {
    const relative = path.posix.join(directory, ".bin", name)
    if (!name || name.includes("/") || name.startsWith(".") || taken.has(relative)) continue
    taken.add(relative)
    const binTarget = path.posix.normalize(path.posix.join("..", alias, file))
    if (binTarget.startsWith("../..")) continue
    link(path.join(root, relative), binTarget)
    const resolved = path.join(root, directory, alias, file)
    if (fs.existsSync(resolved) && fs.realpathSync(resolved).startsWith(fs.realpathSync(root) + path.sep)) fs.chmodSync(resolved, 0o755)
  }
}
const yarnLocations = new Map()
for (const [kind, location, encodedLocator] of plan) {
  if (kind !== "Y") continue
  const locator = JSON.parse(encodedLocator)
  if (!yarnLocations.has(locator)) yarnLocations.set(locator, new Set())
  yarnLocations.get(locator).add(location)
}
if (yarnLocations.size) {
  let state = "__metadata:\\n  version: 1\\n  nmMode: classic\\n"
  for (const [locator, locations] of [...yarnLocations].sort(([a], [b]) => a < b ? -1 : 1))
    state += `${JSON.stringify(locator)}:\\n  locations:\\n${[...locations].sort().map(location => `    - ${JSON.stringify(location)}\\n`).join("")}`
  fs.mkdirSync(path.join(root, "node_modules"), {recursive:true})
  fs.writeFileSync(path.join(root, "node_modules/.yarn-state.yml"), state)
}
'''

_JS_DEPENDENCY_REFERENCES = [
    source_reference("pnpm", "Lockfile format", "https://github.com/pnpm/pnpm/tree/main/lockfile", "Importers, packages and per-peer snapshots of pnpm-lock.yaml v9."),
    source_reference("pnpm", "Virtual store layout", "https://pnpm.io/symlinked-node-modules-structure", "Isolated `.pnpm` store entries linked by relative symlinks."),
    source_reference("npm", "package-lock.json", "https://docs.npmjs.com/cli/configuring-npm/package-lock-json", "Install paths, resolved URLs and SRI integrity per package."),
    source_reference("Bun", "Text lockfile", "https://bun.sh/docs/install/lockfile", "Workspaces and hoisted package keys of bun.lock."),
    source_reference("Yarn", "Lockfile and cache", "https://yarnpkg.com/advanced/lexicon#lockfile", "Descriptor-keyed entries; Berry checksums cover the cache archive."),
    source_reference("rules_js", "npm_translate_lock", "https://github.com/aspect-build/rules_js/blob/main/docs/npm_translate_lock.md", "Per-package fetch and link targets generated from a pnpm lockfile."),
    source_reference("Aube", "Graph hashes", "https://github.com/aubepkg/aube/blob/083c8d28179d9698c5686e4c23af24ca994f9d17/crates/aube-lockfile/src/graph_hash.rs", "Separate archive content identity from dependency-context installation identity and native build engine identity."),
]

javascript_dependencies = target_kind(
    docs = "Reads a workspace's npm, pnpm, Yarn, or Bun lockfile without the network and expands it into one fetch target per locked package and one node_modules target per workspace member, so each build waits only for the packages it uses.",
    attrs = [
        attr("lockfile", "string", default = "\"\"", docs = "Package-relative lockfile. Auto-detected from pnpm-lock.yaml, package-lock.json, bun.lock, or yarn.lock when omitted.", configurable = False),
        attr("resolution", "string", default = "\"frozen\"", docs = "`frozen` reads an existing lock. `update` selects registry dependencies through metadata actions and emits a proposed native lock without changing sources.", configurable = False),
        attr("metadata_generation", "string", default = "\"\"", docs = "Explicit metadata refresh identity, required for update mode. Reuse replays the same cached registry observations; change it to request fresh metadata.", configurable = False),
        attr("berry_yarn", "string", default = "\"\"", docs = "Yarn 4.19.0 CLI JavaScript file, required for Berry update cache encoding. Does not delegate dependency selection to Yarn.", configurable = False),
        attr("resolver_inputs", "list<string>", default = "[\"package.json\", \"pnpm-lock.yaml\", \"pnpm-workspace.yaml\", \".pnpmfile.cjs\", \".pnpmfile.mjs\", \"package-lock.json\", \"bun.lock\", \"yarn.lock\", \".yarnrc\", \".yarnrc.yml\", \".npmrc\", \"bunfig.toml\"]", docs = "Root manifest, lockfile, and package manager configuration read by the resolver. Workspace member manifests are read from the members the lockfile and workspace patterns name.", configurable = False),
        attr("_package_manager", "string", default = "\"\"", docs = "Resolver-owned package manager.", configurable = False),
        attr("_lockfile", "string", default = "\"\"", docs = "Resolver-owned lockfile path.", configurable = False),
        attr("_default_build", "bool", default = "true", docs = "Whether this resolver owns default dependency builds.", configurable = False),
        attr("_optional_resolution", "bool", default = "false", docs = "Keep discovery available when this auxiliary resolver fails. Workspace validation still reports its diagnostics.", configurable = False),
    ] + [attr(name, value_type, docs = "Unsupported native-installer attribute. Remove it from javascript_dependencies; the graph reads the root manifest, native lockfile and supported configuration directly. No native-install fallback is used.", configurable = False) for name, value_type in _JS_NATIVE_INSTALL_ATTRS.items()],
    deps = [dep("deps", ["javascript_dependency_set", "javascript_resolution"], "Per-member node_modules targets and proposed lock emitted by the resolver.")],
    verbs = [verb("build", ["default"])],
    tools = [_JS_DEPS_NODE_TOOL],
    examples = [
        example("javascript-locked-package", name = "Locked JavaScript package", use_when = "Build a CLI or library from a package script using its graph-generated dependency layout."),
        example("javascript-dependencies-pnpm", name = "pnpm workspace dependencies", use_when = "Fetch a pnpm, npm, Yarn, or Bun workspace's locked packages as graph targets."),
        example("javascript-resolution-pnpm", name = "pnpm graph resolution", use_when = "Select pnpm registry dependencies through graph metadata actions and emit a proposed native lock."),
        example("javascript-resolution-yarn", name = "Yarn Classic graph resolution", use_when = "Resolve Yarn Classic registry dependencies and propose a native v1 lock without a global acquisition barrier."),
        example("javascript-resolution-npm", name = "npm graph resolution", use_when = "Resolve npm registry dependencies and propose a native v3 lock while unrelated members continue resolving."),
        example("javascript-resolution-bun", name = "Bun graph resolution", use_when = "Resolve Bun registry dependencies and propose native text lock tuples while unrelated members continue resolving."),
        example("javascript-resolution-berry", name = "Berry graph resolution", use_when = "Resolve Berry descriptors and encode native cache checksums without delegating version selection to Yarn."),
    ],
    source_references = _JS_DEPENDENCY_REFERENCES,
    resolver = _javascript_dependencies_resolver,
    impl = _javascript_dependencies_impl,
)

javascript_package = target_kind(
    docs = "One locked JavaScript package, downloaded and verified against its lockfile integrity. Generated by javascript_dependencies.",
    attrs = _DEPENDENCY_INVENTORY_ATTRS + [
        attr("package_name", "string", required = True, docs = "Package name.", configurable = False),
        attr("version", "string", required = True, docs = "Locked version.", configurable = False),
        attr("url", "string", required = True, docs = "Tarball URL, or a package-relative archive path for a committed Yarn cache.", configurable = False),
        attr("integrity", "string", required = True, docs = "Lockfile integrity: an SRI string, or `sha512:<hex>` for Yarn cache archives.", configurable = False),
        attr("strip_components", "int", default = "1", docs = "Leading archive path components removed when unpacking.", configurable = False),
    ],
    providers = ["javascript_package"],
    verbs = [verb("build", ["default"])],
    examples = [example("javascript-dependencies-pnpm", name = "Locked package fetch", use_when = "Fetch one immutable registry package as a graph target.")],
    impl = _javascript_package_impl,
)

javascript_node_modules = target_kind(
    docs = "The node_modules layout of one workspace member, assembled from the fetched packages in its closure with relative links only. Generated by javascript_dependencies.",
    attrs = _DEPENDENCY_INVENTORY_ATTRS + [
        attr("member", "string", default = "\"\"", docs = "Workspace member directory relative to the lockfile; empty for the root.", configurable = False),
        attr("package_manager", "string", default = "\"npm\"", docs = "Package manager whose layout and `run` command the member uses.", configurable = False),
        attr("node", "string", default = "\"node\"", docs = "Node.js executable that runs the linker.", configurable = False),
        attr("_plan", "list<string>", default = "[]", docs = "Resolver-owned layout plan.", configurable = False),
        attr("_installation", "string", default = "\"\"", docs = "Resolver-owned dependency graph identity shared by compatible member layouts for build-product staging.", configurable = False),
        attr("_unavailable_owner", "string", default = "\"\"", docs = "Owner of diagnostics when dependency resolution failed before generating this layout.", configurable = False),
        attr("_affected_srcs", "list<string>", default = "[]", docs = "Resolver-owned native manifest and configuration paths used for conservative affected-test selection, separate from fetch action inputs.", configurable = False),
        attr("_workspace_bins", "list<string>", default = "[]", docs = "Resolver-owned workspace bin files made executable after source staging.", configurable = False),
        attr("_workspace_manifests", "list<string>", default = "[]", docs = "Resolver-owned manifests required by scripts in this member's closure.", configurable = False),
        attr("_yarn_launcher", "string", default = "\"\"", docs = "Resolver-owned portable yarnPath relative to the module package.", configurable = False),
    ],
    deps = [dep("deps", ["javascript_package"], "Fetched packages in this member's closure."), dep("builds", ["javascript_built_packages"], "Dependency-context build outputs."), dep("resolution", ["javascript_resolution"], "Metadata provenance and selected native lock for this member.")],
    providers = ["javascript_dependency_set"],
    verbs = [verb("build", ["default", "node_modules"])],
    tools = [_JS_DEPS_NODE_TOOL],
    examples = [example("javascript-dependencies-pnpm", name = "Per-member node_modules", use_when = "Assemble a workspace member's locked dependency closure.")],
    impl = _javascript_node_modules_impl,
)
