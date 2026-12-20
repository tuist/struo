def _js_resolution_member_key(member):
    return "js.resolved." + (content_sha256(member)[:16] if member else "root")

def _js_resolution_members(manifests, member):
    names = {manifest.get("name"): path for path, manifest in manifests.items() if manifest.get("name")}
    selected = {"": manifests[""]}
    selected[member] = manifests[member]
    pending = list(selected.keys())
    for index in range(_JS_RESOLUTION_LIMIT):
        if index >= len(pending):
            return selected
        for alias, spec in _js_declared(manifests[pending[index]]).items():
            if not spec.startswith("workspace:"):
                continue
            name = alias
            workspace_spec = spec[len("workspace:"):]
            if "@" in workspace_spec:
                name, _ = _js_split_name(workspace_spec)
            path = names.get(name)
            if path != None and path not in selected:
                selected[path] = manifests[path]
                pending.append(path)
    fail("JavaScript workspace closure exceeds the package limit")

def _js_pnpm_ini_text(value):
    value = value.strip().strip("\ufeff").strip()
    if len(value) >= 2 and value[0] == value[-1] and value[0] in ["\"", "'"]:
        if value[0] == "'":
            value = value[1:-1]
        decoded = json_decode(value, capture_errors = True)
        return decoded["value"] if not decoded["error"] and type(decoded["value"]) == "string" else value
    result = []
    escaped = False
    for char in value.elems():
        if escaped:
            result.append(char if char in "\\;#" else "\\" + char)
            escaped = False
        elif char in ";#":
            break
        elif char == "\\":
            escaped = True
        else:
            result.append(char)
    if escaped:
        result.append("\\")
    return "".join(result).strip()

def _js_registry_resolution(ctx, lockfile, text):
    filename = _basename(lockfile)
    manager = {"yarn.lock": "yarn", "package-lock.json": "npm", "bun.lock": "bun"}.get(filename, "pnpm")
    root = _js_read_manifest(ctx, "")
    if manager == "yarn" and ("__metadata:" in (text or "") or (root.get("packageManager") or "").startswith("yarn@4.")):
        manager = "berry"
    if filename not in ["pnpm-lock.yaml", "yarn.lock", "package-lock.json", "bun.lock"]:
        _diagnostic_fail("javascript.resolution_manager", "resolution", "Graph-owned updates support pnpm v9, npm v3, Bun text, Yarn Classic and Berry v10 locks.", ["Use a frozen lock for this manager"])
    generation = ctx["attrs"].get("metadata_generation") or ""
    if not generation:
        _diagnostic_fail("javascript.metadata_generation", "metadata_generation", "Registry updates require an explicit metadata refresh identity.", ["Set `metadata_generation` to a new value for each authorized refresh; reuse it for offline cache replay"])
    files = ctx["files"]
    registries = _js_registries(files.get(".npmrc") or "")
    berry_yarn = _js_berry_configuration(ctx, root, registries) if manager == "berry" else ""
    for url in registries.values():
        if not (url.startswith("https://") or url.startswith("http://")) or "@" in url.split("://", 1)[1].split("/", 1)[0] or "?" in url or "#" in url:
            _diagnostic_fail("javascript.registry_configuration", "resolution", "Registry metadata requires public HTTP(S) registry URLs without credentials, queries or fragments.", ["Configure a public registry; private credential injection requires the shared execution-time secret API"])
    if manager == "yarn":
        package_manager = root.get("packageManager") or ""
        if package_manager.startswith("yarn@") and not package_manager.startswith("yarn@1.") or (files.get(".yarnrc") or "").strip() or (files.get(".yarnrc.yml") or "").strip():
            _diagnostic_fail("javascript.resolution_configuration", "resolution", "The Classic updater does not implement Yarn configuration overrides or Berry policies.", ["Use a frozen lock for this configuration"])
    if manager == "bun" and (files.get("bunfig.toml") or "").strip():
        _diagnostic_fail("javascript.resolution_configuration", "resolution", "Bun update mode does not implement bunfig.toml installation policies.", ["Use a frozen lock for this configuration"])
    if manager in ["yarn", "npm", "bun", "berry"]:
        for raw in (files.get(".npmrc") or "").replace("\r", "\n").split("\n"):
            line = raw.strip().strip("\ufeff").strip()
            key = line.split("=", 1)[0].strip()
            if line and not line.startswith("#") and not line.startswith(";") and key != "registry" and not (key.startswith("@") and key.endswith(":registry")):
                _diagnostic_fail("javascript.resolution_configuration", "resolution", "This updater supports only public registry mappings in .npmrc.", ["Remove unsupported policies or use a frozen lock"])
    if manager == "pnpm":
        config = yaml_decode(files.get("pnpm-workspace.yaml") or "{}") or {}
        defaults = {"resolvePeersFromWorkspaceRoot": True, "autoInstallPeers": True, "excludeLinksFromLockfile": False, "linkWorkspacePackages": False, "preferWorkspacePackages": False}
        unsupported = any([config.get(key) for key in ["catalog", "catalogs", "overrides", "patchedDependencies", "packageExtensions", "injectWorkspacePackages", "pnpmfile", "globalPnpmfile"]])
        unsupported = unsupported or any([config.get(key, default) != default for key, default in defaults.items()])
        unsupported = unsupported or any([files.get(path) != None for path in [".pnpmfile.cjs", ".pnpmfile.mjs"]])
        npmrc_defaults = {key.lower(): str(default).lower() for key, default in defaults.items()}
        npmrc_policies = {}
        for raw in (files.get(".npmrc") or "").replace("\r", "\n").split("\n"):
            line = raw.strip().strip("\ufeff").strip()
            if not line or line.startswith("#") or line.startswith(";"):
                continue
            if line.startswith("["):
                unsupported = True
                continue
            key, value = line.split("=", 1) if "=" in line else (line, "true")
            key = _js_pnpm_ini_text(key)
            if "${" in key:
                unsupported = True
                continue
            array = key.endswith("[]")
            key = key.removesuffix("[]").replace("-", "").lower()
            if key not in npmrc_defaults and key not in ["pnpmfile", "globalpnpmfile"]:
                continue
            value = _js_unquote(_js_pnpm_ini_text(value))
            npmrc_policies[key] = "array" if array or npmrc_policies.get(key) == "array" else value or "true"
        unsupported = unsupported or any([key in ["pnpmfile", "globalpnpmfile"] or value != npmrc_defaults[key] for key, value in npmrc_policies.items()])
        if unsupported:
            _diagnostic_fail("javascript.resolution_configuration", "resolution", "This workspace uses resolution policies or hooks the Starlark solver does not implement.", ["Use a frozen compatible lock until these policies are supported"])
    manifests = {"": root}
    for member in _js_expand_member_globs(ctx, _js_workspace_patterns(ctx, root, manager)):
        manifests[member] = _js_read_manifest(ctx, member)
    configuration = ctx.get("configuration_preimages")
    if configuration == None:
        _diagnostic_fail("javascript.source_provenance", "resolution", "Graph-owned updates require parsed configuration provenance for safe native lock publication.", ["Load the workspace through the graph loader"])
    reads = dict(ctx["_source_reads"])
    for path, digest in configuration.items():
        reads[path] = {"kind": "absent"} if digest == None else {"kind": "sha256", "digest": digest}
    guards = {"reads": [{"path": path, "expected": expected} for path, expected in sorted(reads.items())], "directories": [entry for _, entry in sorted(ctx["_source_directories"].items())]}
    deferred = []
    members = sorted(manifests.keys())
    locks = []
    runtime = "js.runtime" if manager == "npm" else ""
    for member in members:
        lock_target = _js_resolution_member_key(member)
        locks.append("./" + lock_target)
        args = {
            "manager": manager,
            "files": {name: files[name] for name in ["package.json", "pnpm-workspace.yaml", ".yarnrc.yml"] if name in files},
            "manifests": _js_resolution_members(manifests, member) if manager == "pnpm" else manifests,
            "lock": (text or "") if manager == "yarn" else (json_decode(text, trailing_commas = manager == "bun") if manager in ["npm", "bun"] else yaml_decode(text)) if text else {},
            "berry_yarn": berry_yarn,
            "runtime_target": runtime,
            "lockfile": lockfile,
            "registries": registries,
            "generation": generation,
            "member": member,
            "metadata_targets": {},
            "round": 0,
        }
        deferred.append(_js_registry_round_request(args))
    deferred.append(defer_graph(
        key = "js.lock.merge",
        after = locks,
        implementation = {"yarn": "javascript_merge_yarn_locks", "berry": "javascript_merge_berry_locks", "npm": "javascript_merge_npm_locks", "bun": "javascript_merge_bun_locks"}.get(manager, "javascript_merge_pnpm_locks"),
        promises = {"js.lockfile": "javascript_lockfile"},
        read = {target: [filename] for target in locks},
        args = {"original": text or "", "original_exists": text != None, "lockfile": lockfile, "source_guards": _json_encode(guards)},
    ))
    return {
        "targets": [{"name": runtime, "kind": "javascript_runtime_metadata"}] if runtime else [],
        "roots": [_js_member_target(member) for member in members] + ["js.lockfile"],
        "attrs": {"_package_manager": manager, "_lockfile": lockfile},
        "deferred": deferred,
    }

def _js_registry_round_request(args):
    targets = ["./" + target for target in sorted(args["metadata_targets"].values())]
    if args["runtime_target"]:
        targets.append("./" + args["runtime_target"])
    return defer_graph(
        key = _js_resolution_member_key(args["member"]) + ".round." + str(args["round"]),
        after = targets,
        implementation = "javascript_resolve_registry_round",
        promises = {_js_member_target(args["member"]): "javascript_node_modules", _js_resolution_member_key(args["member"]): "javascript_lockfile"},
        read = {target: ["body"] for target in targets},
        args = args,
    )

def _js_resolution_file(records, filename):
    matches = [record["files"][filename] for record in records if filename in record["files"]]
    if len(matches) != 1:
        fail("JavaScript resolution producer must emit exactly one `" + filename + "`")
    return matches[0]

def javascript_resolve_registry_round(ctx):
    args = ctx["args"]
    metadata = {}
    for name, target in sorted(args["metadata_targets"].items()):
        producer = _js_join(ctx["label"]["package"], target)
        records = ctx["inputs"].get(producer) or []
        metadata[name] = json_decode(_js_resolution_file(records, "body"))
    manager = args["manager"]
    active = [""] + ([args["member"]] if args["member"] else [])
    if manager == "yarn":
        result = javascript_resolve_yarn_classic(args["manifests"], metadata, lock = args["lock"], active_members = active)
    elif manager == "berry":
        result = javascript_resolve_berry(args["manifests"], metadata, lock = args["lock"], active_members = active, registries = args["registries"])
    elif manager == "npm":
        records = ctx["inputs"][_js_join(ctx["label"]["package"], args["runtime_target"])]
        result = javascript_resolve_npm(args["manifests"], metadata, lock = args["lock"], active_members = active, node_version = json_decode(_js_resolution_file(records, "body")))
    elif manager == "bun":
        result = javascript_resolve_bun(args["manifests"], metadata, lock = args["lock"], active_members = active, registries = args["registries"])
    else:
        result = javascript_resolve_pnpm(args["manifests"], metadata, lock = args["lock"])
    if result["status"] == "conflict":
        _diagnostic_fail(result["code"], "resolution", result["message"], ["Correct the dependency declarations or use a supported resolution policy"])
    if result["status"] == "metadata":
        targets = []
        requested = dict(args["metadata_targets"])
        for name in result["packages"]:
            registry = _js_registry_for(args["registries"], name)
            url = registry.rstrip("/") + "/" + name.replace("/", "%2f")
            target = "js.metadata." + content_sha256(url + "\x00" + args["generation"])
            requested[name] = target
            targets.append({"name": target, "kind": "javascript_registry_metadata", "attrs": {"url": url, "generation": args["generation"]}})
        next = dict(args, metadata_targets = requested, round = args["round"] + 1)
        return {"targets": targets, "deferred": [_js_registry_round_request(next)]}
    if manager == "berry":
        return _js_berry_acquisitions(ctx, args, result)
    files = dict(args["files"])
    files[args["lockfile"]] = result["lockfile"]
    model_ctx = dict(ctx, files = files)
    platform = _js_host_platform()
    if manager == "yarn":
        model = _js_read_yarn_classic(model_ctx, result["lockfile"], args["registries"], platform, args["manifests"][""], members = result["members"])
        for key, node in list(model["nodes"].items()):
            package = model["packages"][node["package"]]
            manifest = result["packages"][package["name"] + "@" + package["version"]]
            if not _js_package_ok(manifest, platform):
                model["skipped"]["node:" + key] = True
                model["nodes"].pop(key, None)
    elif manager == "npm":
        model = _js_read_npm(model_ctx, result["lockfile"], args["registries"], platform)
    elif manager == "bun":
        model = _js_read_bun(model_ctx, result["lockfile"], args["registries"], platform)
    else:
        model = _js_read_pnpm(model_ctx, result["lockfile"], args["registries"], platform)
    _js_validate_edges(model_ctx, model)
    emitted = _js_dependency_targets(model_ctx, model, args["lockfile"], only_member = args["member"])
    lock_target = _js_resolution_member_key(args["member"])
    for target in emitted["targets"]:
        if target["kind"] == "javascript_node_modules":
            target.setdefault("dependencies", {})["resolution"] = ["./" + lock_target]
    emitted["targets"].append({"name": lock_target, "kind": "javascript_lockfile", "deps": ctx["after"], "attrs": {"content": result["lockfile"], "filename": _basename(args["lockfile"])}})
    return {"targets": emitted["targets"]}

def javascript_merge_bun_locks(ctx):
    original = ctx["args"]["original"]
    previous = json_decode(original, trailing_commas = True) if original else {}
    merged = dict(previous)
    merged["packages"] = {}
    merged["workspaces"] = {}
    settings = {}
    for producer in sorted(ctx["inputs"].keys()):
        lock = json_decode(_js_resolution_file(ctx["inputs"][producer], "bun.lock"))
        for key, value in lock.items():
            if key in ["packages", "workspaces"]:
                for path, entry in value.items():
                    if path in merged[key] and merged[key][path] != entry:
                        fail("Bun resolution branches disagree about `" + path + "`")
                    merged[key][path] = entry
            else:
                if key in settings and settings[key] != value:
                    fail("Bun resolution branches disagree about lock setting `" + key + "`")
                settings[key] = value
                merged[key] = value
    content = original if merged == previous else _json_encode(merged) + "\n"
    return {"targets": [{"name": "js.lockfile", "kind": "javascript_lockfile", "deps": ctx["after"], "attrs": {
        "content": content,
        "filename": "bun.lock",
        "source": ctx["args"]["lockfile"],
        "source_guards": ctx["args"]["source_guards"],
        "source_digest": content_digest(original, "sha256") if ctx["args"]["original_exists"] else "",
    }}]}

def javascript_merge_npm_locks(ctx):
    original = ctx["args"]["original"]
    previous = json_decode(original) if original else {}
    merged = dict(previous)
    merged["packages"] = {}
    settings = {}
    for producer in sorted(ctx["inputs"].keys()):
        lock = json_decode(_js_resolution_file(ctx["inputs"][producer], "package-lock.json"))
        for key, value in lock.items():
            if key != "packages":
                if key in settings and settings[key] != value:
                    fail("npm resolution branches disagree about lock setting `" + key + "`")
                settings[key] = value
                merged[key] = value
        for path, entry in lock["packages"].items():
            if path in merged["packages"] and merged["packages"][path] != entry:
                fail("npm resolution branches disagree about install path `" + path + "`")
            merged["packages"][path] = entry
    content = original if merged == previous else _json_encode(merged) + "\n"
    return {"targets": [{"name": "js.lockfile", "kind": "javascript_lockfile", "deps": ctx["after"], "attrs": {
        "content": content,
        "filename": "package-lock.json",
        "source": ctx["args"]["lockfile"],
        "source_guards": ctx["args"]["source_guards"],
        "source_digest": content_digest(original, "sha256") if ctx["args"]["original_exists"] else "",
    }}]}

def javascript_merge_yarn_locks(ctx):
    entries = {}
    for producer in sorted(ctx["inputs"].keys()):
        for descriptor, entry in _js_yarn_entries(_js_resolution_file(ctx["inputs"][producer], "yarn.lock")).items():
            if descriptor in entries and entries[descriptor] != entry:
                fail("Yarn resolution branches disagree about `" + descriptor + "`")
            entries[descriptor] = entry
    original = ctx["args"]["original"]
    content = original if entries == _js_yarn_entries(original) else _js_yarn_encode(entries)
    return {"targets": [{"name": "js.lockfile", "kind": "javascript_lockfile", "deps": ctx["after"], "attrs": {
        "content": content,
        "filename": "yarn.lock",
        "source": ctx["args"]["lockfile"],
        "source_guards": ctx["args"]["source_guards"],
        "source_digest": content_digest(original, "sha256") if ctx["args"]["original_exists"] else "",
    }}]}

def javascript_merge_pnpm_locks(ctx):
    original = ctx["args"]["original"]
    previous = yaml_decode(original) if original else {}
    merged = dict(previous)
    settings = {}
    for field in ["importers", "packages", "snapshots"]:
        merged[field] = {}
    for producer in sorted(ctx["inputs"].keys()):
        records = ctx["inputs"][producer]
        lock = yaml_decode(_js_resolution_file(records, "pnpm-lock.yaml"))
        for key, value in lock.items():
            if key not in ["importers", "packages", "snapshots"]:
                if key in settings and settings[key] != value:
                    fail("JavaScript resolution branches disagree about lock setting `" + key + "`")
                settings[key] = value
                merged[key] = value
        for field in ["importers", "packages", "snapshots"]:
            for key, value in lock[field].items():
                current = merged[field].get(key)
                if current != None and current != value:
                    if field != "snapshots" or {k: v for k, v in current.items() if k != "optional"} != {k: v for k, v in value.items() if k != "optional"}:
                        fail("JavaScript resolution branches disagree about `" + key + "`")
                    value = dict(value)
                    if not current.get("optional") or not value.get("optional"):
                        value.pop("optional", None)
                merged[field][key] = value
    content = original if merged == previous else _js_pnpm_encode(merged)
    return {"targets": [{"name": "js.lockfile", "kind": "javascript_lockfile", "deps": ctx["after"], "attrs": {
        "content": content,
        "filename": "pnpm-lock.yaml",
        "source": ctx["args"]["lockfile"],
        "source_guards": ctx["args"]["source_guards"],
        "source_digest": content_digest(original, "sha256") if ctx["args"]["original_exists"] else "",
    }}]}

def _javascript_runtime_metadata_impl(ctx):
    node = _js_node(ctx)
    output = ctx["build_dir"] + "/body"
    run_action(
        argv = [node, "-e", "require('node:fs').writeFileSync(process.argv[1], JSON.stringify(process.versions.node))", execution_path(output)],
        outputs = [output],
        network = "deny",
        toolchain_identity = "struo.javascript.runtime.v1\x00" + _js_node_identity(node),
    )
    return {"label_id": ctx["label"]["id"], "target_kind": "javascript_runtime_metadata"}

def _javascript_registry_metadata_impl(ctx):
    url = _configured_attr(ctx, "url", "")
    if not (url.startswith("https://") or url.startswith("http://")) or "@" in url.split("://", 1)[1].split("/", 1)[0]:
        fail("Registry metadata needs an HTTP(S) URL without credentials")
    fetch_response(
        url = url,
        destination = ctx["build_dir"] + "/metadata",
        trust_identity = "struo.javascript.public-registry.v1",
        refresh_identity = _configured_attr(ctx, "generation", ""),
        max_bytes = 16 * 1024 * 1024,
        identifier = ctx["label"]["id"] + ":metadata",
    )
    return {"label_id": ctx["label"]["id"], "target_kind": "javascript_registry_metadata"}

def _javascript_lockfile_impl(ctx):
    filename = _configured_attr(ctx, "filename", "pnpm-lock.yaml")
    if filename not in ["pnpm-lock.yaml", "package-lock.json", "yarn.lock", "bun.lock"]:
        fail("Unsupported native JavaScript lock filename")
    source = _configured_attr(ctx, "source", "")
    digest = _configured_attr(ctx, "source_digest", "")
    if source:
        _js_check_path(ctx, source)
        if "\\" in source or ":" in source or "\r" in source or "\x00" in source or any([part in ["", "."] for part in source.split("/")]):
            fail("Source destination must be a safe relative path")
        if digest and (len(digest) != 64 or any([char not in "0123456789abcdefABCDEF" for char in digest.elems()])):
            fail("source_digest must be a 64-digit SHA256 hex string or empty for an absent source")
    output = ctx["build_dir"] + "/" + filename
    content = _configured_attr(ctx, "content", "")
    write_path(output, content)
    if source:
        expected = {"kind": "sha256", "digest": digest} if digest else {"kind": "absent"}
        proposal = json_decode(_configured_attr(ctx, "source_guards", "{}"))
        proposal["updates"] = [{
            "destination": _js_join(ctx["label"]["package"], source),
            "expected": expected,
            "change": {"kind": "output", "path": filename, "digest": content_digest(content, "blake3")},
        }]
        write_path(ctx["build_dir"] + "/source-proposal.json", _json_encode(proposal))
    return {"label_id": ctx["label"]["id"], "target_kind": "javascript_lockfile", "javascript_lockfile": output}

javascript_runtime_metadata = target_kind(
    docs = "The selected Node.js runtime version observed as a cacheable graph input to npm engine selection.",
    providers = ["javascript_resolution"],
    verbs = [verb("build", ["default"])],
    tools = [_JS_DEPS_NODE_TOOL],
    examples = [example("javascript-resolution-npm", name = "npm runtime metadata", use_when = "Resolve npm engine constraints using a declared runtime observation.")],
    impl = _javascript_runtime_metadata_impl,
)

javascript_registry_metadata = target_kind(
    docs = "One bounded registry metadata response, acquired as a cacheable graph action under an explicit refresh identity. Does not select versions.",
    attrs = [attr("url", "string", required = True, configurable = False), attr("generation", "string", required = True, configurable = False)],
    providers = ["javascript_resolution"],
    verbs = [verb("build", ["default"])],
    tools = [_JS_DEPS_NODE_TOOL],
    examples = [example("javascript-resolution-pnpm", name = "Registry metadata", use_when = "Acquire registry metadata for a Starlark dependency selection round.")],
    impl = _javascript_registry_metadata_impl,
)

javascript_lockfile = target_kind(
    docs = "A proposed native lockfile emitted as a graph output, never written into workspace sources by a build or cache restoration.",
    attrs = [
        attr("content", "string", required = True, configurable = False),
        attr("filename", "string", default = "\"pnpm-lock.yaml\"", configurable = False),
        attr("source", "string", default = "\"\"", configurable = False, docs = "Package-relative native lock destination. When set, emit a source transaction proposal, never apply it."),
        attr("source_digest", "string", default = "\"\"", configurable = False, docs = "Observed raw-byte SHA256 of the source, or empty when the source was absent."),
        attr("source_guards", "string", default = "\"{}\"", configurable = False, docs = "Resolver-captured semantic file and directory preimages for explicit source publication."),
    ],
    deps = [dep("deps", ["javascript_resolution"], "Registry observations or converged member locks retained as explicit resolution provenance.")],
    providers = ["javascript_resolution"],
    verbs = [verb("build", ["default"])],
    examples = [example("javascript-resolution-pnpm", name = "Proposed native lock", use_when = "Inspect native-compatible dependency resolution without mutating source locks.", entrypoint = "javascript_dependencies")],
    impl = _javascript_lockfile_impl,
)
