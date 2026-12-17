def _cargo_git_parts(source):
    location, _, pin = source.removeprefix("git+").partition("#")
    url, _, query = location.partition("?")
    return (url, query, pin)

def _cargo_git_pin(args, source):
    url, query, pin = _cargo_git_parts(source)
    if pin:
        return pin
    retained = sorted(_unique([package["source"].partition("#")[2] for package in args["locked"] if package["source"].partition("#")[0] == source and "#" in package["source"]]))
    if len(retained) > 1:
        fail("Cargo Git source has conflicting retained commits")
    if retained:
        return retained[0]
    kind, reference = form_urldecode(query, lossy = True)[0] if query else ("", "")
    if kind == "rev" and len(reference) in [40, 64] and all([character in "0123456789abcdefABCDEF" for character in reference.elems()]):
        return reference.lower()
    return (args.get("git_revisions") or {}).get(source)

def _cargo_git_source_attrs(args, url, revision, submodules = "recursive"):
    git_attrs = {"url": url, "revision": revision, "checksum": "", "submodules": submodules}
    if _rust_attr(args["ctx"], "build_script_sources", {}):
        git_attrs["_materialize_before_dependent_analysis"] = True
    return git_attrs

def _cargo_git_round(args, request, repository):
    url, query, _ = _cargo_git_parts(repository)
    revision = _cargo_git_pin(args, repository)
    if revision == None:
        expression = (args.get("git_expressions") or {}).get(repository)
        name = _cargo_graph_name(args["ctx"], ["git-refs", repository] + ([expression] if expression != None else []))
        target = {"name": name, "kind": "cargo_registry_metadata", "attrs": {"url": "git+" + url, "refresh": _rust_attr(args["ctx"], "metadata_refresh", "retained-v1")}}
        if expression != None:
            target["attrs"]["git_revision"] = expression
            target["attrs"]["git_object_prefix"] = _cargo_git_is_object_prefix(expression)
        return {"targets": [target], "deferred": [defer_graph(key = name + "_ready", after = ["./" + name], read = {"./" + name: ["body"]}, implementation = "cargo_git_revision" if expression != None else "cargo_git_refs", promises = args["promises"], build_deps = _cargo_graph_committed(args), args = _cargo_pack_args(dict(args, git_request = request, git_repository = repository, git_producer = name)))]}
    submodules = "recursive" if not request.get("git", False) or repository in (args.get("git_recursive") or {}) else "omit"
    name_parts = ["git-source", url, revision] + (["omit"] if submodules == "omit" else [])
    name = _cargo_graph_name(args["ctx"], name_parts)
    targets = []
    emitted = dict(args.get("git_emitted") or {})
    if name not in emitted:
        targets.append({"name": name, "kind": "cargo_source", "attrs": _cargo_git_source_attrs(args, url, revision, submodules)})
        emitted[name] = True
    paths = ["**/Cargo.toml", "Cargo.toml"] if request.get("git", False) else ([_cargo_graph_index_path(request["name"])] if request["name"] else ["config.json"])
    return {"targets": targets, "deferred": [defer_graph(key = _cargo_graph_name(args["ctx"], ["git-read", request["key"], submodules]), after = ["./" + name], read = {"./" + name: paths}, implementation = "cargo_git_metadata", promises = args["promises"], build_deps = _cargo_graph_committed(args), args = _cargo_pack_args(dict(args, git_request = request, git_repository = repository, git_revision = revision, git_producer = name, git_submodules = submodules, git_emitted = emitted)))]}

def _cargo_git_batch_round(args, items):
    for request, repository in items:
        if _cargo_git_pin(args, repository) == None:
            return _cargo_git_round(args, request, repository)
    targets = []
    read = {}
    batch = []
    emitted = dict(args.get("git_emitted") or {})
    git_recursive = args.get("git_recursive") or {}
    for request, repository in items:
        url, _, _ = _cargo_git_parts(repository)
        revision = _cargo_git_pin(args, repository)
        submodules = "recursive" if repository in git_recursive else "omit"
        name_parts = ["git-source", url, revision] + (["omit"] if submodules == "omit" else [])
        name = _cargo_graph_name(args["ctx"], name_parts)
        if name not in emitted:
            targets.append({"name": name, "kind": "cargo_source", "attrs": _cargo_git_source_attrs(args, url, revision, submodules)})
            emitted[name] = True
        read["./" + name] = ["**/Cargo.toml", "Cargo.toml"]
        batch.append({"request": request, "repository": repository, "url": url, "revision": revision, "producer": name, "submodules": submodules})
    return {"targets": targets, "deferred": [defer_graph(key = _cargo_graph_name(args["ctx"], ["git-read-batch", [item["request"]["key"] + ":" + item["submodules"] for item in batch]]), after = sorted(read), read = read, implementation = "cargo_git_batch_metadata", promises = args["promises"], build_deps = _cargo_graph_committed(args), args = _cargo_pack_args(dict(args, git_batch = batch, git_emitted = emitted)))]}

def _cargo_git_is_object_prefix(reference):
    base = reference.partition("~")[0].partition("^")[0].partition("@{")[0]
    return len(base) >= 4 and len(base) <= 64 and all([character in "0123456789abcdefABCDEF" for character in base.elems()])

def _cargo_git_expression(refs, reference):
    if reference.startswith("refs/"):
        return reference if reference in refs and not any([operator in reference for operator in ["^", "~", "@{"]]) else None
    base = reference.partition("~")[0].partition("^")[0].partition("@{")[0]
    suffix = reference[len(base):]
    for name in [base, "refs/" + base, "refs/tags/" + base, "refs/heads/" + base, "refs/remotes/" + base, "refs/remotes/" + base + "/HEAD"]:
        if name.startswith("refs/tags/") and name in refs:
            return name + suffix
        if name.startswith("refs/remotes/origin/"):
            branch = name.removeprefix("refs/remotes/origin/")
            if branch == "HEAD" and "HEAD" in refs:
                return refs["HEAD"] + suffix
            remote = "refs/heads/" + branch
            if remote in refs:
                return remote + suffix
    if _cargo_git_is_object_prefix(reference):
        return reference
    return None

def cargo_git_refs(ctx):
    args = _cargo_unpack_args(ctx["args"])
    refs = {}
    for line in _cargo_graph_input(ctx, args["git_producer"])["files"]["body"].split("\n"):
        value, separator, name = line.partition("\t")
        if separator and len(value) in [40, 64] and all([character in "0123456789abcdefABCDEF" for character in value.elems()]):
            refs[name] = value.lower()
    _, query, _ = _cargo_git_parts(args["git_repository"])
    kind, reference = form_urldecode(query, lossy = True)[0] if query else ("", "")
    tags = ["refs/tags/" + reference + "^{}", "refs/tags/" + reference]
    expression = _cargo_git_expression(refs, reference) if kind == "rev" else None
    names = ["HEAD"] if not query else (["refs/heads/" + reference] if kind == "branch" else (tags if kind == "tag" else ([expression + "^{}", expression] if expression != None else [])))
    matches = [refs[name] for name in names if name in refs]
    if not matches:
        if expression != None:
            expressions = dict(args.get("git_expressions") or {})
            expressions[args["git_repository"]] = expression
            return _cargo_git_round(dict(args, git_expressions = expressions), args["git_request"], args["git_repository"])
        fail("Cargo Git reference was not advertised: `" + query + "`")
    revisions = dict(args.get("git_revisions") or {})
    revisions[args["git_repository"]] = matches[0]
    return _cargo_graph_round(dict(args, git_revisions = revisions))

def cargo_git_revision(ctx):
    args = _cargo_unpack_args(ctx["args"])
    body = _cargo_graph_input(ctx, args["git_producer"])["files"]["body"]
    revision = body.removesuffix("\n")
    if not body.endswith("\n") or len(revision) not in [40, 64] or not all([character in "0123456789abcdef" for character in revision.elems()]):
        fail("Cargo Git revision observation did not return one exact commit")
    revisions = dict(args.get("git_revisions") or {})
    revisions[args["git_repository"]] = revision
    return _cargo_graph_round(dict(args, git_revisions = revisions))

def _cargo_lexical_path(path):
    # Manifests join relative dependency paths without resolving `..`, and a
    # Git checkout is read as a file listing, so fold the path the way the
    # filesystem would before matching it against that listing.
    rooted = path.startswith("/")
    parts = []
    for part in path.split("/"):
        if part == "..":
            if parts and parts[-1] != "..":
                parts.pop()
            elif not rooted:
                parts.append(part)
        elif part not in ["", "."]:
            parts.append(part)
    return ("/" if rooted else "") + "/".join(parts)

def _cargo_git_load_packages(args, output, request, repository, revision, producer, submodules):
    files = output["files"]
    has_submodules = ".gitmodules" in output["entries"]
    url, _, _ = _cargo_git_parts(repository)
    source = repository.partition("#")[0] + "#" + revision
    registries = {name: value["index"] for name, value in (_cargo_config_document(args["ctx"]).get("registries") or {}).items() if value.get("index")}
    documents = {}
    for path, text in files.items():
        parsed = toml_decode(text, capture_errors = True)
        if parsed.get("error") == None and type(parsed.get("value")) == "dict":
            documents[path] = parsed["value"]
    git_patches = args.get("git_patches") or []
    repo_base = repository.partition("#")[0]
    match_sources = (request["source"], repository, source)
    wanted_names = {}
    if request.get("name"):
        wanted_names[request["name"]] = True
    for pkg in args.get("locked") or []:
        pkg_source = pkg.get("source") or ""
        if pkg_source in match_sources or pkg_source.partition("#")[0] == repo_base:
            wanted_names[pkg["name"]] = True
    for pkg in args.get("packages") or []:
        for dep in pkg.get("dependencies") or []:
            dep_source = dep.get("source") or ""
            if dep_source in match_sources or dep_source.partition("#")[0] == repo_base:
                wanted_names[dep["name"]] = True
    for patch in git_patches:
        patch_source = patch.get("source") or ""
        if patch_source in match_sources or patch_source.partition("#")[0] == repo_base:
            wanted_names[patch["name"]] = True
    if wanted_names:
        queue = [path for path in sorted(documents) if type(documents[path].get("package")) == "dict" and documents[path]["package"].get("name") in wanted_names]
    else:
        queue = [path for path in sorted(documents) if documents[path].get("package")]
    visited = {path: True for path in queue}
    repo_root = _workspace_absolute(output["output"])
    repo_norm = _cargo_lexical_path(_cargo_comparison_path(repo_root))
    loaded = []
    for _ in range(len(documents)):
        if not queue:
            break
        path = queue.pop(0)
        document = documents[path]
        if not document.get("package"):
            continue
        prefix = path.removesuffix("Cargo.toml")
        ancestors = prefix.rstrip("/").split("/") if prefix else []
        workspace_path = "Cargo.toml"
        for count in range(len(ancestors) + 1):
            candidate = "/".join(ancestors[:count])
            candidate = candidate + "/Cargo.toml" if candidate else "Cargo.toml"
            if documents.get(candidate, {}).get("workspace") != None:
                workspace_path = candidate
        explicit = document["package"].get("workspace")
        if explicit != None:
            if _is_absolute_path(explicit):
                fail("Cargo Git workspace escapes its pinned repository")
            parts = [part for part in ancestors if part]
            for part in explicit.split("/"):
                if part == "..":
                    if not parts:
                        fail("Cargo Git workspace escapes its pinned repository")
                    parts.pop()
                elif part not in ["", "."]:
                    parts.append(part)
            workspace_path = "/".join(parts + ["Cargo.toml"])
        root = _workspace_absolute(output["output"] + ("/" + prefix.rstrip("/") if prefix else ""))
        workspace_root = _workspace_absolute(output["output"] + ("/" + workspace_path.removesuffix("/Cargo.toml") if "/" in workspace_path else ""))
        layout = [entry.removeprefix(prefix) for entry in output["entries"] if entry.startswith(prefix)]
        workspace_prefix = workspace_path.removesuffix("Cargo.toml")
        readmes = [name for name in _CARGO_DEFAULT_READMES if name in layout and host_file_exists(root + "/" + name)]
        workspace_files = [name for name in _CARGO_DEFAULT_READMES if workspace_prefix + name in output["entries"] and host_file_exists(workspace_root + "/" + name)]
        package = _cargo_manifest_package(document, root, workspace = documents.get(workspace_path) or {}, workspace_root = workspace_root, registries = registries, files = readmes, workspace_files = workspace_files)
        dependencies = []
        for dependency in package["dependencies"]:
            if dependency.get("path") != None:
                dep_norm = _cargo_lexical_path(_cargo_comparison_path(dependency["path"]))
                if not _cargo_path_within(dep_norm, repo_norm):
                    fail("Cargo Git path dependency escapes its pinned repository")
                dep_manifest = "Cargo.toml" if dep_norm == repo_norm else (dep_norm.removeprefix(repo_norm + "/") + "/Cargo.toml")
                if dep_manifest in documents and dep_manifest not in visited:
                    visited[dep_manifest] = True
                    queue.append(dep_manifest)
                dependency = dict(dependency, path = None, source = source)
            elif dependency["source"].startswith("registry+") or dependency["source"].startswith("sparse+"):
                dependency = dict(dependency, source = _cargo_registry_source(dependency["source"]))
            dependencies.append(dependency)
        targets = _cargo_manifest_targets(package, document, layout)
        patch_sources = sorted(_unique([patch["patched_source"] for patch in git_patches if patch["name"] == package["name"] and patch["source"] in (request["source"], source)]))
        loaded.append(dict(package, source = source, dependencies = dependencies, targets = targets, workspace_member = False, proc_macro = any(["proc-macro" in target["kind"] for target in targets]), patch_sources = patch_sources, _graph_source_root = output["output"] + ("/" + prefix.rstrip("/") if prefix else ""), _graph_producer = producer, _graph_git_has_submodules = has_submodules and submodules != "recursive", _graph_git_url = url, _graph_git_revision = revision, _graph_git_subdir = prefix.rstrip("/")))
    return source, loaded, has_submodules

def _cargo_git_apply_sources(args, sources):
    packages = [dict(package, dependencies = [dict(dependency, source = sources.get(dependency.get("source"), dependency.get("source"))) for dependency in package["dependencies"]]) for package in args["packages"]]
    git_patches = [dict(patch, source = sources.get(patch["source"], patch["source"])) for patch in (args.get("git_patches") or [])]
    return dict(args, packages = packages, git_sources = sources, git_patches = git_patches)

def cargo_git_metadata(ctx):
    args = _cargo_unpack_args(ctx["args"])
    request = args["git_request"]
    output = _cargo_graph_input(ctx, args["git_producer"])
    files = output["files"]
    if request.get("git", False):
        submodules = args.get("git_submodules", "recursive")
        source, loaded, has_submodules = _cargo_git_load_packages(args, output, request, args["git_repository"], args["git_revision"], args["git_producer"], submodules)
        if submodules == "omit" and has_submodules and request.get("name") and not any([pkg["name"] == request["name"] for pkg in loaded]):
            git_recursive = dict(args.get("git_recursive") or {})
            git_recursive[args["git_repository"]] = True
            return _cargo_graph_round(dict(args, git_recursive = git_recursive))
        sources = dict(args.get("git_sources") or {})
        sources[request["source"]] = source
        args = _cargo_git_apply_sources(dict(args, packages = list(args["packages"]) + loaded), sources)
        args["seen"][_json_encode([source, "git"])] = True
    else:
        if not request["name"]:
            args["registries"][request["source"]] = json_decode(files["config.json"])
        else:
            path = _cargo_graph_index_path(request["name"])
            if path in files:
                args["registry_packages"].extend(_cargo_registry_packages(files[path], request["source"], request["name"], max_work = 2000000, compact = True))
    args["seen"][request["key"]] = True
    return _cargo_graph_round(args)

def cargo_git_batch_metadata(ctx):
    args = _cargo_unpack_args(ctx["args"])
    sources = dict(args.get("git_sources") or {})
    packages = list(args["packages"])
    git_recursive = dict(args.get("git_recursive") or {})
    for item in args["git_batch"]:
        request = item["request"]
        output = _cargo_graph_input(ctx, item["producer"])
        source, loaded, has_submodules = _cargo_git_load_packages(args, output, request, item["repository"], item["revision"], item["producer"], item["submodules"])
        if item["submodules"] == "omit" and has_submodules and request.get("name") and not any([pkg["name"] == request["name"] for pkg in loaded]):
            git_recursive[item["repository"]] = True
            continue
        sources[request["source"]] = source
        packages.extend(loaded)
        args["seen"][_json_encode([source, "git"])] = True
        args["seen"][request["key"]] = True
    args = _cargo_git_apply_sources(dict(args, packages = packages, git_recursive = git_recursive), sources)
    return _cargo_graph_round(args)
